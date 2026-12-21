//! Planes Studio works out from the whole image while a person edits, for
//! what the canvas cannot draw from one pixel and the maps a stretch reads:
//! the luminance of red, green and blue stretched together, and the fine
//! blur that star-core compression measures detail against.
//!
//! A plane is worked out by a task on a thread of its own, from the store
//! at full resolution, with its progress shown in the status line. When it
//! is done the canvas draws from a source that adds it to the store's
//! channels, and its tiles load again. Until then the canvas draws without
//! it and says what it is waiting for.

use crate::image_steps::Region;
use crate::store_tiles::{BandState, StoreTiles};
use crate::studio_model::{RegionReader, StarCatalogChange};
use crate::tiles::{TileKey, TileSource, TILE};
use seiza_compose::ReferenceRegion;
use std::sync::atomic::{AtomicU32, Ordering};

/// What a plane holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DerivedKind {
    /// The luminance of three bands stretched together, red, green and
    /// blue in that order.
    Luminance,
    /// The plain mean of three bands stretched together, red, green and
    /// blue, which each reads in the sky instead of their luminance so the
    /// sky's noise stays neutral.
    Average,
    /// The fine blur of one band, or of the luminance of three, for
    /// star-core compression.
    Fine,
    /// The stars of one of the bands, `bands[pick]`, reduced by
    /// `amount_milli` thousandths as Seiza's star reduction does: each star
    /// drawn smaller about its center, with the stars found once from the
    /// brightest of the bands so the bands' colors keep.
    ReducedStars { pick: usize, amount_milli: u32 },
    /// The stars of one input (`pick`) of those a Star stretch stretches
    /// together, stretched as Seiza's RGB star stretch does at
    /// `amount_milli` thousandths: each star sample over the range of the
    /// inputs with their stars, then a midtones curve. `bands` are the
    /// inputs as their star removal left them, then the stars of each in
    /// the same order: red, green and blue and their stars for the stars
    /// of that group, or one input and its stars. Above 0, `reduced_milli`
    /// thousandths of Seiza's star reduction then draw the stretched stars
    /// smaller. In an HDR picture, `hdr` holds where the stars leave the
    /// curve for the headroom and how far above SDR white the brightest
    /// star reaches, both in thousandths (of the stretched brightness, and
    /// of a stop); `None` ends them at white.
    StretchedStars {
        pick: usize,
        amount_milli: u32,
        /// The Star stretch's Preserve highlights, in thousandths.
        preserve_milli: u32,
        /// Whether the curve is run on the brightest of the stars' channels
        /// at each pixel, with its gain given to the others, so each star
        /// keeps its color.
        keep_color: bool,
        reduced_milli: u32,
        hdr: Option<(u32, u32)>,
        /// Whether the stars, taken above white by `hdr`, are brought back
        /// under it with each pixel's color kept: an SDR picture's Star
        /// stretch with a Headroom amount.
        under_white: bool,
    },
    /// One channel (`channel`: red, green or blue) of the colors the Gaia
    /// catalog gives the stars of one band, `bands[0]`, as multipliers of
    /// a layer that shows those stars: each star's color in the samples of
    /// the star, and 1 everywhere else. `amount_milli` thousandths is how
    /// strongly the colors show, 1000 as the catalog measured them, and
    /// `change` whether a star keeps its brightness. The plane holds the
    /// multipliers divided by [`star_tint_range`]. See
    /// `seiza_compose::StarTints`.
    StarTint {
        channel: u8,
        amount_milli: u32,
        change: StarCatalogChange,
    },
    /// One channel of the file a file layer shows, read from the
    /// picture's copy of it.
    File { layer: uuid::Uuid, channel: u8 },
    /// One channel of what a processing tool step in the Combine or Finish
    /// stage made, read from the file it wrote: its result, or the stars a
    /// star removal took out.
    Tool {
        step: uuid::Uuid,
        channel: u8,
        stars: bool,
    },
}

/// Which plane: what it holds, of which bands in which states, as the
/// stretch reads them (0 to 1 over the stretch's range).
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedKey {
    pub kind: DerivedKind,
    /// The bands it is made from: one, or red, green and blue.
    pub bands: Vec<usize>,
    /// Each band's state.
    pub states: Vec<BandState>,
    /// The stretch's range, as the physical values that become 0 and 1.
    pub range: (f32, f32),
}

/// Where one band's samples come from in a state: its tile channel, and the
/// corrected channel blended in by an amount.
#[derive(Clone, Copy, Debug)]
pub struct BandRead {
    pub plane: usize,
    pub corrected: Option<(usize, f32)>,
    /// What a canvas sample of 1 stands for in the band's tiles. A plane
    /// the canvas blends into the band, such as its stars reduced, is
    /// kept over the same scale.
    pub scale: f32,
    /// Whether the store holds the band stretched for display.
    pub display: bool,
}

/// A plane worked out from the whole image, with its pyramid of means.
pub struct DerivedPlane {
    pub key: DerivedKey,
    /// Each level's width, height and samples, full resolution first.
    levels: Vec<(usize, usize, Vec<f32>)>,
    /// The largest sample: what a canvas sample of 1 stands for.
    pub scale: f32,
}

impl DerivedPlane {
    /// The memory the plane's samples take, every level counted.
    pub fn bytes(&self) -> usize {
        self.levels
            .iter()
            .map(|(_, _, samples)| samples.len() * std::mem::size_of::<f32>())
            .sum()
    }

    /// The plane's samples over `rect` at full resolution, kept within 0
    /// and the plane's scale as the canvas's tiles are. A missing sample is
    /// not a number, which Seiza's render leaves the plane's layer out by.
    pub fn read(&self, rect: ReferenceRegion) -> Vec<f32> {
        let (width, height, samples) = &self.levels[0];
        let mut out = Vec::with_capacity(rect.width * rect.height);
        for y in rect.y..rect.y + rect.height {
            for x in rect.x..rect.x + rect.width {
                let value = if x < *width && y < *height {
                    samples[y * width + x]
                } else {
                    f32::NAN
                };
                out.push(if value.is_finite() {
                    value.clamp(0.0, self.scale)
                } else {
                    f32::NAN
                });
            }
        }
        out
    }

    /// One canvas tile of the plane, as floats over its scale, with
    /// [`crate::tiles::NO_SAMPLE`] where the plane has no sample.
    pub fn tile(&self, key: TileKey, out: &mut [f32]) {
        let Some((width, height, samples)) = self.levels.get(key.level as usize) else {
            return;
        };
        let tile = TILE as usize;
        let (x0, y0) = (key.x as usize * tile, key.y as usize * tile);
        for y in 0..tile {
            for x in 0..tile {
                let (px, py) = (x0 + x, y0 + y);
                if px >= *width || py >= *height {
                    continue;
                }
                let value = samples[py * width + px];
                let value = if value.is_finite() {
                    (value / self.scale).clamp(0.0, 1.0)
                } else {
                    crate::tiles::NO_SAMPLE
                };
                out[y * tile + x] = value;
            }
        }
    }
}

/// How many kept planes a picture's folder holds at most: the oldest are
/// removed when a new one is kept.
const KEPT_PLANES: usize = 16;

/// What starts a kept plane's file.
const KEPT_MAGIC: &[u8; 8] = b"PGPLANE1";

/// The file a plane worked out from the store is kept in, so opening the
/// picture again reads it and does not work it out again: in `folder`,
/// named by the store's key, the plane's key and how its bands are read.
/// `None` for a plane that is read from a file of its own, which is not
/// kept twice.
pub fn kept_path(
    folder: &std::path::Path,
    store_key: &str,
    key: &DerivedKey,
    reads: &[BandRead],
) -> Option<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    if matches!(
        key.kind,
        DerivedKind::File { .. } | DerivedKind::Tool { .. }
    ) || store_key.is_empty()
    {
        return None;
    }
    let named = format!("{}|{store_key}|{key:?}|{reads:?}", crate::SCENE_VERSION);
    let digest: String = Sha256::digest(named.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Some(folder.join(format!("plane-{digest}.bin")))
}

/// Reads the plane kept at `path` for `key`. `None` when there is none, or
/// it is not whole.
pub fn read_kept(path: &std::path::Path, key: &DerivedKey) -> Option<DerivedPlane> {
    let bytes = std::fs::read(path).ok()?;
    let mut at = 0usize;
    let mut take = |count: usize| -> Option<&[u8]> {
        let part = bytes.get(at..at.checked_add(count)?)?;
        at += count;
        Some(part)
    };
    if take(8)? != KEPT_MAGIC {
        return None;
    }
    let scale = f32::from_le_bytes(take(4)?.try_into().ok()?);
    let count = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
    let mut levels = Vec::with_capacity(count);
    for _ in 0..count {
        let width = u64::from_le_bytes(take(8)?.try_into().ok()?) as usize;
        let height = u64::from_le_bytes(take(8)?.try_into().ok()?) as usize;
        let samples: Vec<f32> = take(width.checked_mul(height)?.checked_mul(4)?)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|sample| f32::from_le_bytes(*sample))
            .collect();
        levels.push((width, height, samples));
    }
    (!levels.is_empty() && at == bytes.len()).then(|| DerivedPlane {
        key: key.clone(),
        levels,
        scale,
    })
}

/// Keeps `plane` at `path`, written beside its place and renamed over it,
/// and removes the oldest kept planes of the folder past
/// [`KEPT_PLANES`]. A plane that cannot be kept is worked out again next
/// time.
pub fn keep(path: &std::path::Path, plane: &DerivedPlane) {
    let Some(folder) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(folder).is_err() {
        return;
    }
    let mut bytes = Vec::new();
    bytes.extend_from_slice(KEPT_MAGIC);
    bytes.extend_from_slice(&plane.scale.to_le_bytes());
    bytes.extend_from_slice(&(plane.levels.len() as u32).to_le_bytes());
    for (width, height, samples) in &plane.levels {
        bytes.extend_from_slice(&(*width as u64).to_le_bytes());
        bytes.extend_from_slice(&(*height as u64).to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
    }
    let partial = path.with_extension("bin.partial");
    let written = std::fs::write(&partial, &bytes).and_then(|()| std::fs::rename(&partial, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
        return;
    }
    // The oldest go once the folder holds more than it keeps.
    let mut kept: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("plane-") && name.ends_with(".bin")
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    kept.sort();
    let extra = kept.len().saturating_sub(KEPT_PLANES);
    for (_, old) in kept.into_iter().take(extra) {
        let _ = std::fs::remove_file(old);
    }
}

/// The plane `key` names, from the store at full resolution. `stop` is
/// asked between strips of the store, and ends the work when it is true.
pub fn work_out(
    store: &StoreTiles,
    key: &DerivedKey,
    reads: &[BandRead],
    progress: &AtomicU32,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<DerivedPlane, String> {
    let level = store
        .full_level()
        .ok_or_else(|| "the store has no levels".to_string())?;
    let shape = level.shape();
    let (width, height) = (shape.width, shape.height);
    if let DerivedKind::StretchedStars {
        pick,
        amount_milli,
        preserve_milli,
        keep_color,
        reduced_milli,
        hdr,
        under_white,
    } = key.kind
    {
        return stretched_stars(
            store,
            key,
            reads,
            StarStretch {
                pick,
                amount_milli,
                preserve_milli,
                keep_color,
                reduced_milli,
                hdr,
                under_white,
            },
            progress,
            stop,
        );
    }
    if let DerivedKind::StarTint {
        channel,
        amount_milli,
        change,
    } = key.kind
    {
        return star_tint(
            store,
            key,
            reads,
            (channel, amount_milli, change),
            progress,
            stop,
        );
    }
    let (black, white) = key.range;
    let span = (white - black).max(f32::MIN_POSITIVE);
    let unit = |value: f32| (value - black) / span;
    let mut values = vec![f32::NAN; width * height];
    // For reduced stars: the brightest of the bands at each pixel, which
    // the stars are found on, while `values` holds the one reduced.
    let reduced = match key.kind {
        DerivedKind::ReducedStars { pick, amount_milli } if pick < reads.len() => {
            Some((pick, amount_milli))
        }
        DerivedKind::ReducedStars { .. } => return Err("no such band to reduce".to_string()),
        DerivedKind::Tool { .. } | DerivedKind::File { .. } => {
            return Err("it is read from its file".to_string());
        }
        DerivedKind::StretchedStars { .. } | DerivedKind::StarTint { .. } => {
            unreachable!("worked out above")
        }
        _ => None,
    };
    let mut brightest = if reduced.is_some() {
        vec![f32::NAN; width * height]
    } else {
        Vec::new()
    };
    // The store's channels the bands are in, which a strip reads alone.
    let (planes, reads) = planes_read(reads);
    let reads = reads.as_slice();
    let channels = planes.len();
    let strip = 256.min(height.max(1));
    let mut y = 0;
    while y < height {
        if stop() {
            return Err(crate::render::STOPPED.to_string());
        }
        let rows = strip.min(height - y);
        let samples = level
            .read_planes(Region::new(0, y, width, rows), &planes)
            .map_err(|error| error.to_string())?;
        let band = |read: &BandRead, pixel: usize| -> f32 {
            let at = pixel * channels;
            let mut value = samples[at + read.plane];
            if let Some((corrected, amount)) = read.corrected {
                value += (samples[at + corrected] - value) * amount;
            }
            unit(value)
        };
        for pixel in 0..width * rows {
            if let Some((pick, _)) = reduced {
                // Stars are bright on black: a value below black is none.
                values[y * width + pixel] = band(&reads[pick], pixel).max(0.0);
                brightest[y * width + pixel] = reads
                    .iter()
                    .map(|read| band(read, pixel).max(0.0))
                    .fold(f32::NEG_INFINITY, f32::max);
                continue;
            }
            values[y * width + pixel] = match reads {
                [red, green, blue] if key.kind == DerivedKind::Average => {
                    (band(red, pixel) + band(green, pixel) + band(blue, pixel)) / 3.0
                }
                [red, green, blue] => seiza_stretch::rgb_luminance(
                    band(red, pixel),
                    band(green, pixel),
                    band(blue, pixel),
                ),
                [one] => band(one, pixel),
                _ => f32::NAN,
            };
        }
        y += rows;
        // Reading is most of the work; the blur and the pyramid the rest.
        progress.store((800 * y / height) as u32, Ordering::Relaxed);
    }
    if key.kind == DerivedKind::Fine {
        values = seiza_stretch::fine_luminance(&values, width, height);
    }
    if let Some((_, amount_milli)) = reduced {
        // Stars the store holds as stacked are not stretched yet; they
        // are found on the brightest band stretched as Seiza's star
        // stretch does by default, where its floor is set. Stars the
        // store stretched for display are found as they are: stretched
        // again, their background would pass for stars and none would be
        // found.
        if !reads.iter().any(|read| read.display) {
            let gain = 3.0_f32.powi(5);
            for value in &mut brightest {
                let x = value.clamp(0.0, 1.0);
                *value = gain * x / (1.0 + (gain - 1.0) * x);
            }
        }
        values = reduce_stars(&values, &brightest, width, height, amount_milli);
    }
    progress.store(900, Ordering::Relaxed);
    let scale = match reduced {
        // The canvas blends the reduced stars into their band before the
        // band's stretch, reading both over one scale: the band's. Over a
        // scale of their own, the reduced stars read brighter than the
        // stars they replace.
        Some((pick, _)) => reads[pick].scale.max(f32::MIN_POSITIVE),
        None => values
            .iter()
            .copied()
            .filter(|value| value.is_finite())
            .fold(f32::MIN_POSITIVE, f32::max),
    };
    let mut levels = vec![(width, height, values)];
    while levels.len() < store.pyramid().levels as usize {
        let (w, h, last) = levels.last().expect("a level");
        levels.push(halve(last, *w, *h));
    }
    progress.store(1000, Ordering::Relaxed);
    Ok(DerivedPlane {
        key: key.clone(),
        levels,
        scale,
    })
}

impl DerivedPlane {
    /// A plane of `samples`, `width` by `height`, with `levels` levels of
    /// means.
    pub fn of_samples(
        key: DerivedKey,
        width: usize,
        height: usize,
        samples: Vec<f32>,
        levels: usize,
    ) -> Self {
        let scale = samples
            .iter()
            .copied()
            .filter(|value| value.is_finite())
            .fold(f32::MIN_POSITIVE, f32::max);
        let mut pyramid = vec![(width, height, samples)];
        while pyramid.len() < levels.max(1) {
            let (w, h, last) = pyramid.last().expect("a level");
            pyramid.push(halve(last, *w, *h));
        }
        Self {
            key,
            levels: pyramid,
            scale,
        }
    }
}

/// The Sun's Gaia BP − RP: the star a Catalog color draws white.
const WHITE_BP_RP: f64 = seiza_compose::SOLAR_BP_RP as f64;

/// One channel of the Gaia catalog's colors for the stars of one band, as
/// [`DerivedKind::StarTint`] says. The stars are found on the band as the
/// store holds it, each Gaia star on the picture is matched to the star it
/// falls on, and a star's color is what a camera with red, green and blue
/// filters, calibrated to draw a star like the Sun white, records of a
/// star of that Gaia color.
fn star_tint(
    store: &StoreTiles,
    key: &DerivedKey,
    reads: &[BandRead],
    (channel, amount_milli, change): (u8, u32, StarCatalogChange),
    progress: &AtomicU32,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<DerivedPlane, String> {
    let [read] = reads else {
        return Err("a catalog color reads the stars of one input".to_string());
    };
    if channel > 2 {
        return Err("no such channel of a catalog color".to_string());
    }
    let level = store
        .full_level()
        .ok_or_else(|| "the store has no levels".to_string())?;
    let shape = level.shape();
    let (width, height) = (shape.width, shape.height);
    // The catalog first: a picture without a plate solve or a catalog says
    // so before the store is read.
    let gaia = store.catalog_stars()?;
    let mut stars = vec![f32::NAN; width * height];
    let strip = 256.min(height.max(1));
    let mut y = 0;
    while y < height {
        if stop() {
            return Err(crate::render::STOPPED.to_string());
        }
        let rows = strip.min(height - y);
        let samples = level
            .read_planes(Region::new(0, y, width, rows), &[read.plane])
            .map_err(|error| error.to_string())?;
        stars[y * width..(y + rows) * width].copy_from_slice(&samples);
        y += rows;
        progress.store((500 * y / height) as u32, Ordering::Relaxed);
    }
    progress.store(600, Ordering::Relaxed);
    let plane = star_tint_plane(
        &stars,
        width,
        height,
        &gaia,
        channel,
        amount_milli as f32 / 1000.0,
        change,
    )?
    .into_iter()
    .map(|value| value / star_tint_range(change))
    .collect();
    drop(stars);
    if stop() {
        return Err(crate::render::STOPPED.to_string());
    }
    progress.store(900, Ordering::Relaxed);
    let mut plane = DerivedPlane::of_samples(
        key.clone(),
        width,
        height,
        plane,
        store.pyramid().levels as usize,
    );
    // The plane is read as it is: the canvas's tiles and the renderer's
    // reads agree only over a scale of 1. A multiplier above 1 is kept
    // below it by the tint's range.
    plane.scale = 1.0;
    progress.store(1000, Ordering::Relaxed);
    Ok(plane)
}

/// What a stored sample of 1 stands for in a plane of catalog colors
/// changed as `change` says: the scene multiplies the plane by it. A tint
/// that keeps a star's luminance has multipliers above 1, up to the inverse
/// of the smallest luminance weight for a tint all of one channel; a
/// catalog star's tint at the strongest Catalog color stays well within 8.
pub fn star_tint_range(change: StarCatalogChange) -> f32 {
    match change {
        StarCatalogChange::Hue => 8.0,
        StarCatalogChange::HueAndBrightness => 1.0,
    }
}

/// One channel, 0 red to 2 blue, of the multipliers that give the stars of
/// the linear plane `stars` the colors of the Gaia stars `gaia`, at `amount`
/// of a layer's Catalog color: each star's tint, and 1 everywhere else. A
/// star the catalog does not list takes the typical tint of the listed
/// ones, so it is not left white beside them. Each tint is in the working
/// space, which the tints multiply the stars in, and which color
/// calibration carries red, green and blue into too. With `change` the hue
/// alone, each tint keeps the star's luminance in the working space.
fn star_tint_plane(
    stars: &[f32],
    width: usize,
    height: usize,
    gaia: &[seiza_compose::ColorReferenceStar],
    channel: u8,
    amount: f32,
    change: StarCatalogChange,
) -> Result<Vec<f32>, String> {
    let patches = seiza_compose::StarPatches::find_linear(stars, width, height);
    let mut model = seiza_compose::spectral::SpectralModel::chroma_rgb_imx571();
    model.space = Some(crate::canvas::WORKING_SPACE);
    let tints = seiza_compose::StarTints::from_catalog(&patches, gaia, &model, WHITE_BP_RP)
        .map_err(|error| error.to_string())?
        .color_unlisted();
    if tints.matched() == 0 {
        return Err("no Gaia star with a color is on a star of the layer".to_string());
    }
    let change = match change {
        StarCatalogChange::Hue => seiza_compose::TintChange::Hue(crate::canvas::WORKING_SPACE),
        StarCatalogChange::HueAndBrightness => seiza_compose::TintChange::HueAndBrightness,
    };
    let [red, green, blue] = tints
        .planes(&patches, amount, change)
        .map_err(|error| error.to_string())?;
    Ok(match channel {
        0 => red,
        1 => green,
        _ => blue,
    })
}

/// The stretched stars `key` names, from the store at full resolution: two
/// passes, the first for the range of the inputs with their stars, the
/// second for the stars stretched over it, as Seiza's RGB star stretch.
/// What a plane of stretched stars is asked for: see
/// [`DerivedKind::StretchedStars`].
struct StarStretch {
    pick: usize,
    amount_milli: u32,
    preserve_milli: u32,
    keep_color: bool,
    reduced_milli: u32,
    hdr: Option<(u32, u32)>,
    under_white: bool,
}

/// The Star stretch's curve of a star sample over the range of the inputs
/// with their stars (0 to 1), at an amount of `amount_milli`
/// thousandths: Seiza's RGB star stretch, the midtones curve
/// `g x / (1 + (g − 1) x)` with `g = 3^amount`, which is PixInsight's
/// histogram transformation with its midtones at `1 / (1 + g)`.
///
/// With `hdr` (where the stars leave SDR, and how far above white, both in
/// thousandths: of the stretched brightness, and of a stop), a star brighter
/// than that start takes more light: its light on the extended sRGB curve is
/// multiplied by `2^(stops · s)`, where `s` rises smoothly from 0 at the
/// start to 1 a quarter of the brightness range above it, or at SDR white
/// when that is nearer (`s = t²(3 − 2t)`). Every star brighter than that
/// takes the whole boost, so the start chooses which stars go above white:
/// a lower start takes fainter stars, and more of each star's glow. The
/// curve keeps its value and slope at the start, so no edge shows where a
/// star's glow crosses it, and a value above the picture's peak is held
/// there.
///
/// Returns the curve and the largest value it gives.
/// How far above the start, in stretched brightness, a star takes the
/// whole boost: see [`star_curve`].
const STAR_HDR_RAMP: f64 = 0.25;

/// The Star stretch's curve up to SDR white at `amount`, and the roll-off
/// that preserves its highlights at `preserve`, from 0 to 1.
///
/// The curve is Seiza's RGB star stretch, `g x / (1 + (g − 1) x)` with
/// `g = 3^amount`. At the starting amount of 5 it draws a star at a
/// twentieth of the brightest at 0.93 and one at a tenth at 0.96, in every
/// channel, so every core is white. With `preserve` above 0 the curve is
/// kept up to a knee, at `0.95 − 0.65 · preserve` of white, and above it
/// continues as Seiza's tail with no headroom does: a roll-off that
/// reaches white at the brightest star. A star at a tenth of the brightest
/// is then at about 0.8 at a `preserve` of a half, and red, green and blue
/// keep their difference in the core. `None` at 0, or when the curve
/// leaves the tail no room.
pub fn star_sdr_curve(
    amount: f64,
    preserve: f64,
) -> (seiza_stretch::ResolvedCurve, Option<seiza_stretch::HdrTail>) {
    let gain = 3.0_f64.powf(amount);
    let curve = seiza_stretch::ResolvedCurve::Mtf {
        shadows: 0.0,
        midtone: 1.0 / (1.0 + gain),
        highlights: 1.0,
    };
    let preserve = preserve.clamp(0.0, 1.0);
    let tail = (preserve > 0.0)
        .then(|| {
            seiza_stretch::HdrTail::resolve(
                curve,
                seiza_stretch::HdrTailParams {
                    knee: 0.95 - 0.65 * preserve,
                    headroom: 0.0,
                    white: 1.0,
                    relax: seiza_stretch::ROLL_OFF_RELAX,
                },
            )
        })
        .flatten();
    (curve, tail)
}

pub fn star_curve(
    amount_milli: u32,
    preserve_milli: u32,
    hdr: Option<(u32, u32)>,
) -> (impl Fn(f64) -> f32, f32) {
    use seiza_stretch::{extended_srgb_decode, extended_srgb_encode};
    let (curve, tail) = star_sdr_curve(
        f64::from(amount_milli) / 1000.0,
        f64::from(preserve_milli) / 1000.0,
    );
    let boost = hdr.filter(|(_, stops)| *stops > 0).map(|(from, stops)| {
        (
            (f64::from(from) / 1000.0).clamp(0.0, 0.99),
            f64::from(stops) / 1000.0,
        )
    });
    let peak = boost.map_or(1.0, |(_, stops)| extended_srgb_encode(stops.exp2() as f32));
    let map = move |x: f64| {
        let x = x.clamp(0.0, 1.0);
        let sdr = match &tail {
            Some(tail) => tail.map(curve, x as f32),
            None => curve.map(x as f32),
        };
        match boost {
            Some((from, stops)) if f64::from(sdr) > from => {
                let ramp = STAR_HDR_RAMP.min(1.0 - from);
                let t = ((f64::from(sdr) - from) / ramp).clamp(0.0, 1.0);
                let s = t * t * (3.0 - 2.0 * t);
                let light = extended_srgb_decode(sdr) * (stops * s).exp2() as f32;
                extended_srgb_encode(light).min(peak)
            }
            _ => sdr,
        }
    };
    (map, peak)
}

/// The store's channels that `reads` take, each once, and `reads` again
/// with each channel as its place among those: what a read of those
/// channels alone ([`crate::studio_model::StoreLevel::read_planes`]) is
/// read with.
pub(crate) fn planes_read(reads: &[BandRead]) -> (Vec<usize>, Vec<BandRead>) {
    let mut planes: Vec<usize> = Vec::new();
    let mut place = |plane: usize| {
        planes
            .iter()
            .position(|known| *known == plane)
            .unwrap_or_else(|| {
                planes.push(plane);
                planes.len() - 1
            })
    };
    let placed = reads
        .iter()
        .map(|read| BandRead {
            plane: place(read.plane),
            corrected: read
                .corrected
                .map(|(corrected, amount)| (place(corrected), amount)),
            ..*read
        })
        .collect();
    (planes, placed)
}

/// What a pass over the store is handed for each pixel: the pixel's place,
/// the inputs with their stars, and their stars.
type EachPixel<'a> = dyn FnMut(usize, &[f32], &[f32]) + 'a;

fn stretched_stars(
    store: &StoreTiles,
    key: &DerivedKey,
    reads: &[BandRead],
    StarStretch {
        pick,
        amount_milli,
        preserve_milli,
        keep_color,
        reduced_milli,
        hdr,
        under_white,
    }: StarStretch,
    progress: &AtomicU32,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<DerivedPlane, String> {
    if reads.is_empty() || !reads.len().is_multiple_of(2) {
        return Err("stretched stars read each input and then the stars of each".to_string());
    }
    if pick >= reads.len() / 2 {
        return Err("no such input of stars".to_string());
    }
    let level = store
        .full_level()
        .ok_or_else(|| "the store has no levels".to_string())?;
    let shape = level.shape();
    let (width, height) = (shape.width, shape.height);
    // The store's channels the inputs and their stars are in, each once: a
    // store holds many more, and a pass reads these alone.
    let (planes, reads) = planes_read(reads);
    let (starless, stars) = reads.split_at(reads.len() / 2);
    let channels = planes.len();
    let strip = 256.min(height.max(1));
    // Each pass reads the store in strips and hands each pixel's inputs
    // with their stars, and their stars, to `each`.
    let pass = |each: &mut EachPixel, part: u32| -> Result<(), String> {
        let (mut with, mut star) = (vec![0.0; stars.len()], vec![0.0; stars.len()]);
        let mut y = 0;
        while y < height {
            if stop() {
                return Err(crate::render::STOPPED.to_string());
            }
            let rows = strip.min(height - y);
            let samples = level
                .read_planes(Region::new(0, y, width, rows), &planes)
                .map_err(|error| error.to_string())?;
            let value = |read: &BandRead, pixel: usize| -> f32 {
                let at = pixel * channels;
                let mut value = samples[at + read.plane];
                if let Some((corrected, amount)) = read.corrected {
                    value += (samples[at + corrected] - value) * amount;
                }
                value
            };
            for pixel in 0..width * rows {
                for (channel, read) in stars.iter().enumerate() {
                    star[channel] = value(read, pixel);
                    with[channel] = value(&starless[channel], pixel) + star[channel];
                }
                each(y * width + pixel, &with, &star);
            }
            y += rows;
            progress.store(part * 400 + (400 * y / height) as u32, Ordering::Relaxed);
        }
        Ok(())
    };
    let timing_start = std::time::Instant::now();
    let (curve, top) = star_curve(amount_milli, preserve_milli, hdr);
    // In an SDR picture the stars that the headroom took above white come
    // back under it: the brightest of a pixel's channels along a roll-off
    // from where the stars left the curve, and the others scaled with it.
    // Each channel rose by its own brightness, so a blue star's blue is
    // further above its red than the curve alone leaves it, and the
    // roll-off keeps that.
    let roll_off = (under_white && top > 1.0).then(|| seiza_compose::roll_off::RollOff {
        knee: hdr.map_or(1.0, |(from, _)| from as f32 / 1000.0),
        peak: 1.0,
        ceiling: None,
    });
    let under = |brightest: f32| match roll_off {
        Some(roll_off) => roll_off.curve(brightest),
        None => brightest,
    };
    let reduced = reduced_milli > 0;
    // The first pass keeps what the curve is run on and takes the range of
    // the inputs with their stars, which the curve's scale comes from: the
    // store is read once for both. `own` is the picked channel's stars and
    // `lead` the brightest of the stars' channels, at each pixel.
    let leads = keep_color || roll_off.is_some() || reduced;
    let mut own = vec![f32::NAN; width * height];
    let mut lead = if leads {
        vec![f32::NAN; width * height]
    } else {
        Vec::new()
    };
    let (mut floor, mut peak) = (f32::INFINITY, f32::NEG_INFINITY);
    pass(
        &mut |at, with, star| {
            if with.iter().any(|value| !value.is_finite()) {
                return;
            }
            for value in with {
                floor = floor.min(*value);
                peak = peak.max(*value);
            }
            own[at] = star[pick];
            if leads {
                lead[at] = star.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            }
        },
        0,
    )?;
    if !peak.is_finite() {
        return Err("the inputs of the stars have no samples".to_string());
    }
    // As Seiza's RGB star stretch: a range of at least 1.
    let scale = (f64::from(peak) - f64::from(floor.min(0.0))).max(1.0);
    let stretch = |star: f32| curve(f64::from(star) / scale);
    let mut values = vec![f32::NAN; width * height];
    let mut brightest = if reduced {
        vec![f32::NAN; width * height]
    } else {
        Vec::new()
    };
    if keep_color {
        // The brightest channel of the stars at each pixel, and the picked
        // channel: what the curve is run on, and what takes its gain.
        for (lead, own) in lead.iter_mut().zip(&mut own) {
            if lead.is_finite() {
                *lead = lead.max(0.0);
                *own = own.max(0.0);
            } else {
                *own = 0.0;
            }
        }
        // The stars, found where Seiza's star stretch at its starting
        // amount draws them, so the same stars are found at any setting.
        let found_on: Vec<f32> = lead
            .iter()
            .map(|lead| found_star_level(*lead, scale))
            .collect();
        let stars_found = seiza_compose::StarPatches::find(&found_on, width, height);
        drop(found_on);
        let mut peaks = vec![0.0_f32; stars_found.len()];
        for (at, lead) in lead.iter().enumerate() {
            if let Some(found) = stars_found.star_at(at) {
                peaks[found] = peaks[found].max(*lead);
            }
        }
        // Each star's color, from the ring of its light that is well below
        // its peak, where no frame clipped; from all of it for a star too
        // small to have such a ring.
        let mut ring = vec![[0.0_f64; MAX_STAR_CHANNELS]; stars_found.len()];
        let mut whole = vec![[0.0_f64; MAX_STAR_CHANNELS]; stars_found.len()];
        pass(
            &mut |at, with, star| {
                if with.iter().any(|value| !value.is_finite()) {
                    return;
                }
                let Some(found) = stars_found.star_at(at) else {
                    return;
                };
                let in_ring = in_color_ring(lead[at], peaks[found]);
                for (channel, value) in star.iter().take(MAX_STAR_CHANNELS).enumerate() {
                    let value = f64::from(value.max(0.0));
                    whole[found][channel] += value;
                    if in_ring {
                        ring[found][channel] += value;
                    }
                }
            },
            1,
        )?;
        let colors: Vec<Option<[f32; MAX_STAR_CHANNELS]>> = ring
            .iter()
            .zip(&whole)
            .map(|(ring, whole)| star_color(ring).or_else(|| star_color(whole)))
            .collect();
        for at in 0..width * height {
            if !lead[at].is_finite() {
                continue;
            }
            let star = stars_found
                .star_at(at)
                .and_then(|found| Some(colors[found]?[pick.min(MAX_STAR_CHANNELS - 1)]));
            let stretched = under(stretch(lead[at]));
            values[at] = stretched * star_share(own[at], lead[at], star);
            if reduced {
                brightest[at] = stretched;
            }
        }
    } else {
        for at in 0..width * height {
            if !own[at].is_finite() {
                continue;
            }
            let picked = stretch(own[at]);
            if !leads {
                values[at] = picked;
                continue;
            }
            // The curve never falls, so the brightest channel's stars are
            // the brightest after it too.
            let lead = stretch(lead[at]).max(0.0);
            let stretched = under(lead);
            values[at] = if lead > 0.0 {
                picked * (stretched / lead)
            } else {
                picked
            };
            if reduced {
                brightest[at] = stretched;
            }
        }
    }
    drop((own, lead));
    let timing_passes = timing_start.elapsed();
    if reduced {
        values = reduce_stars(&values, &brightest, width, height, reduced_milli);
    }
    progress.store(900, Ordering::Relaxed);
    let mut levels = vec![(width, height, values)];
    while levels.len() < store.pyramid().levels as usize {
        let (w, h, last) = levels.last().expect("a level");
        levels.push(halve(last, *w, *h));
    }
    progress.store(1000, Ordering::Relaxed);
    if std::env::var_os("PSF_STUDIO_TIMING").is_some() {
        eprintln!(
            "stretched stars {pick}: {width}x{height}, passes {:?}, all {:?}",
            timing_passes,
            timing_start.elapsed()
        );
    }
    Ok(DerivedPlane {
        key: key.clone(),
        levels,
        // Stretched stars run from 0 to 1, or up to the HDR peak.
        scale: if roll_off.is_some() { 1.0 } else { top },
    })
}

/// The most channels of stars a Star stretch keeps the color of together:
/// red, green and blue.
const MAX_STAR_CHANNELS: usize = 3;

/// The level `lead`, the brightest channel of the stars at a pixel over
/// `scale`, has for finding stars: Seiza's star stretch at its starting
/// amount of 5, whatever the Star stretch is set to.
fn found_star_level(lead: f32, scale: f64) -> f32 {
    if !lead.is_finite() {
        return f32::NAN;
    }
    let gain = 3.0_f64.powi(5);
    let x = (f64::from(lead) / scale).clamp(0.0, 1.0);
    (gain * x / (1.0 + (gain - 1.0) * x)) as f32
}

/// Whether a pixel whose brightest channel is `lead` counts toward the
/// color of a star whose brightest pixel is at `peak`: all of the star but
/// its core, the pixels above half of the peak. The core may have clipped
/// in the frames, and then has no color of its own. Everything outside it
/// counts, since the channels' stars differ in width: a ring close to the
/// core has more of the narrow channel's light than the star has.
fn in_color_ring(lead: f32, peak: f32) -> bool {
    lead <= 0.5 * peak
}

/// A star's color from the sums of its channels: each channel's share of
/// the brightest. `None` when the sums hold no light.
fn star_color(sums: &[f64; MAX_STAR_CHANNELS]) -> Option<[f32; MAX_STAR_CHANNELS]> {
    let top = sums.iter().copied().fold(0.0_f64, f64::max);
    (top > 0.0).then(|| sums.map(|sum| (sum / top) as f32))
}

/// The share of the curve's value that a channel of stars takes at a pixel
/// when the Star stretch keeps color. `own` is the channel and `lead` the
/// brightest channel at the pixel. `star` is the channel's share in the
/// color of the star the pixel belongs to.
///
/// A pixel of a star takes the star's one color, so a core that clipped in
/// the frames, and an edge where the channels' stars differ in size or
/// place, are the color of the star and not of the pixel. A pixel of no
/// star keeps its own proportion, and one with no light has none to keep.
fn star_share(own: f32, lead: f32, star: Option<f32>) -> f32 {
    if lead <= 0.0 {
        return 0.0;
    }
    star.unwrap_or_else(|| (own / lead).clamp(0.0, 1.0))
}

/// One band's stars, `stars`, reduced by `amount_milli` thousandths with
/// Seiza's star reduction, the stars found on `brightest`, the brightest of
/// the bands reduced together.
fn reduce_stars(
    stars: &[f32],
    brightest: &[f32],
    width: usize,
    height: usize,
    amount_milli: u32,
) -> Vec<f32> {
    seiza_compose::StarPatches::find(brightest, width, height)
        .reduce(stars, amount_milli as f32 / 1000.0)
}

/// A level of half the width and height: each sample the mean of the
/// finite ones of the two by two it covers, as the store's pyramid is.
fn halve(samples: &[f32], width: usize, height: usize) -> (usize, usize, Vec<f32>) {
    let (half_width, half_height) = (width.div_ceil(2), height.div_ceil(2));
    let mut out = vec![f32::NAN; half_width * half_height];
    for y in 0..half_height {
        for x in 0..half_width {
            let (mut sum, mut count) = (0.0_f32, 0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (sx, sy) = (2 * x + dx, 2 * y + dy);
                if sx < width && sy < height {
                    let value = samples[sy * width + sx];
                    if value.is_finite() {
                        sum += value;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                out[y * half_width + x] = sum / count as f32;
            }
        }
    }
    (half_width, half_height, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A star on a Gaia star redder than the Sun keeps its red and loses
    /// blue, one on a bluer star the other way, and a star the catalog does
    /// not list takes the typical tint of the two.
    #[test]
    fn catalog_colors_tint_each_star_and_leave_the_sky() {
        let (width, height) = (96, 32);
        let mut stars = vec![0.0_f32; width * height];
        for (cx, peak) in [(16.0_f32, 0.8_f32), (48.0, 0.5), (80.0, 0.3)] {
            for (at, value) in stars.iter_mut().enumerate() {
                let (x, y) = ((at % width) as f32 - cx, (at / width) as f32 - 16.0);
                *value += peak * (-(x * x + y * y) / 6.0).exp();
            }
        }
        let gaia = |x: f64, bp_rp: f32| seiza_compose::ColorReferenceStar {
            x,
            y: 16.0,
            g: 11.0,
            bp_rp: Some(bp_rp),
            source_id: None,
        };
        let listed = [gaia(16.0, 2.4), gaia(48.0, 0.1)];
        let darker = StarCatalogChange::HueAndBrightness;
        let plane = |channel: u8, amount: f32| {
            star_tint_plane(&stars, width, height, &listed, channel, amount, darker).unwrap()
        };
        let at = |x: usize| 16 * width + x;
        let (red, green, blue) = (plane(0, 1.0), plane(1, 1.0), plane(2, 1.0));
        // The red star.
        assert_eq!(red[at(16)], 1.0);
        assert!(blue[at(16)] < green[at(16)] && green[at(16)] < 1.0);
        // The blue star.
        assert_eq!(blue[at(48)], 1.0);
        assert!(red[at(48)] < green[at(48)] && green[at(48)] < 1.0);
        // The unlisted star lies between the two.
        assert!(blue[at(80)] > blue[at(16)] && blue[at(80)] <= 1.0);
        assert!(red[at(80)] > red[at(48)] && red[at(80)] <= 1.0);
        // The sky is unchanged.
        for channel in [&red, &green, &blue] {
            assert_eq!(channel[at(32)], 1.0);
            assert_eq!(channel[0], 1.0);
        }
        // Twice the amount is the tint squared.
        let doubled = plane(2, 2.0);
        assert!((doubled[at(16)] - blue[at(16)] * blue[at(16)]).abs() < 1e-6);
        // The hue alone keeps each star's luminance in the working space,
        // in the same hue.
        let hue = |channel: u8| {
            star_tint_plane(
                &stars,
                width,
                height,
                &listed,
                channel,
                1.0,
                StarCatalogChange::Hue,
            )
            .unwrap()
        };
        let (hue_red, hue_green, hue_blue) = (hue(0), hue(1), hue(2));
        let space = crate::canvas::WORKING_SPACE;
        for x in [16, 48, 80] {
            let kept = [hue_red[at(x)], hue_green[at(x)], hue_blue[at(x)]];
            assert!((space.luma(kept) - 1.0).abs() < 1e-4, "{kept:?}");
            let ratio = kept[2] / blue[at(x)];
            assert!((kept[0] / red[at(x)] - ratio).abs() < 1e-4);
        }
        assert!(hue_red[at(16)] > 1.0);
        assert_eq!(hue_red[at(32)], 1.0);
        // With no Gaia star on a star there is nothing to color by.
        assert!(star_tint_plane(&stars, width, height, &[], 0, 1.0, darker).is_err());
    }

    /// A tint that keeps a star's luminance fits its plane's range for any
    /// star the catalog colors, at the strongest Catalog color.
    #[test]
    fn hue_tints_fit_their_range() {
        let model = seiza_compose::spectral::SpectralModel::chroma_rgb_imx571();
        let most = crate::studio_model::STAR_CATALOG_COLOR_MOST;
        let range = star_tint_range(StarCatalogChange::Hue);
        let space = crate::canvas::WORKING_SPACE;
        let mut largest = 0.0_f32;
        for step in 0..=120 {
            let bp_rp = -0.5 + f64::from(step) * 0.05;
            let tint = model
                .star_rgb(bp_rp, WHITE_BP_RP)
                .unwrap()
                .map(|value| value.powf(most));
            let luma = space.luma(tint);
            largest = tint
                .into_iter()
                .fold(largest, |largest, value| largest.max(value / luma));
        }
        assert!(largest > 1.0 && largest < range, "{largest}");
    }

    /// A plane kept on disk reads back as it was, by the store's key and
    /// its own; a file that is not whole is not read, and the oldest kept
    /// planes go past the number a folder keeps.
    #[test]
    fn a_kept_plane_reads_back_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let key = DerivedKey {
            kind: DerivedKind::Luminance,
            bands: vec![0, 1, 2],
            states: vec![BandState::default(); 3],
            range: (0.0, 1.0),
        };
        let plane = DerivedPlane {
            key: key.clone(),
            levels: vec![(2, 2, vec![0.0, 0.25, f32::NAN, 1.0]), (1, 1, vec![0.5])],
            scale: 1.5,
        };
        let reads = [BandRead {
            plane: 0,
            corrected: None,
            scale: 1.0,
            display: false,
        }];
        let path = kept_path(folder.path(), "channels:1", &key, &reads).unwrap();
        assert_ne!(
            Some(&path),
            kept_path(folder.path(), "channels:2", &key, &reads).as_ref()
        );
        assert!(read_kept(&path, &key).is_none());
        keep(&path, &plane);
        let read = read_kept(&path, &key).unwrap();
        assert_eq!(read.scale, 1.5);
        assert_eq!(read.levels[1], plane.levels[1]);
        assert!(read.levels[0].2[2].is_nan() && read.levels[0].2[3] == 1.0);
        // Cut short, it is not a plane.
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() - 3]).unwrap();
        assert!(read_kept(&path, &key).is_none());
        // A plane read from its own file is not kept.
        let file = DerivedKey {
            kind: DerivedKind::File {
                layer: uuid::Uuid::nil(),
                channel: 0,
            },
            ..key.clone()
        };
        assert!(kept_path(folder.path(), "channels:1", &file, &reads).is_none());
        for at in 0..KEPT_PLANES + 3 {
            keep(&folder.path().join(format!("plane-{at:02}.bin")), &plane);
        }
        let kept = std::fs::read_dir(folder.path()).unwrap().count();
        assert_eq!(kept, KEPT_PLANES);
    }

    /// Keeping color, a pixel in a star takes the star's one color, which
    /// is measured from all of the star but its core.
    #[test]
    fn keeping_color_gives_a_star_one_color() {
        // A pixel of no star keeps its own proportion to the brightest.
        assert!((star_share(0.2, 0.4, None) - 0.5).abs() < 1e-6);
        assert_eq!(star_share(0.0, 0.0, None), 0.0);
        // In a star the star's color wins over the pixel's own, in the core
        // and at the edge alike.
        assert_eq!(star_share(0.9, 1.0, Some(0.5)), 0.5);
        assert_eq!(star_share(0.02, 0.02, Some(0.5)), 0.5);
        assert_eq!(star_share(0.0, 0.0, Some(0.5)), 0.0);
        // The color is measured from all of the star but its core.
        assert!(in_color_ring(0.3, 1.0) && in_color_ring(0.01, 1.0));
        assert!(!in_color_ring(0.8, 1.0));
        // A color is each channel's share of the brightest.
        assert_eq!(star_color(&[1.0, 2.0, 4.0]), Some([0.25, 0.5, 1.0]));
        assert_eq!(star_color(&[0.0; 3]), None);
        // Stars are found at one level whatever the Star stretch's amount.
        assert!((found_star_level(0.5, 1.0) - 243.0 * 0.5 / 122.0).abs() < 1e-5);
        assert!(found_star_level(f32::NAN, 1.0).is_nan());
    }

    /// Preserve highlights keeps the Star stretch's curve below a knee and
    /// rolls off above it to white at the brightest star, so stars a tenth
    /// and a half as bright as the brightest are drawn apart. At 0 the
    /// curve is Seiza's star stretch alone, which draws both near white.
    #[test]
    fn preserve_highlights_keeps_bright_stars_apart() {
        let (plain, _) = star_curve(5000, 0, None);
        let gain = 3.0_f64.powi(5);
        for x in [0.001, 0.05, 0.5] {
            let expected = (gain * x / (1.0 + (gain - 1.0) * x)) as f32;
            assert!((plain(x) - expected).abs() < 1e-5, "{x}");
        }
        assert!(plain(0.1) > 0.96 && plain(0.5) > 0.995);
        let (kept, top) = star_curve(5000, 500, None);
        assert_eq!(top, 1.0);
        // The knee is at 0.625: below it the curve is as it was.
        assert!((kept(0.001) - plain(0.001)).abs() < 1e-5);
        assert!(kept(0.1) < 0.9 && kept(0.1) > 0.625, "{}", kept(0.1));
        assert!(kept(0.5) > kept(0.1) + 0.05, "{} {}", kept(0.1), kept(0.5));
        assert!((kept(1.0) - 1.0).abs() < 1e-3, "{}", kept(1.0));
        let mut last = 0.0;
        for step in 0..=1000 {
            let value = kept(f64::from(step) / 1000.0);
            assert!(value >= last, "{step}");
            last = value;
        }
        // More of it holds the stars further back.
        let (most, _) = star_curve(5000, 1000, None);
        assert!(most(0.1) < kept(0.1));
        // In an HDR picture the boost starts from the preserved curve.
        let (hdr, peak) = star_curve(5000, 500, Some((750, 2000)));
        assert!((hdr(1.0) - peak).abs() < 1e-3 && peak > 1.5);
    }

    /// Without HDR the star curve is Seiza's RGB star stretch; with it, a
    /// star the curve draws white reaches the peak, stars brighter than the
    /// start rise above white, and below the start nothing changes.
    #[test]
    fn the_star_curve_takes_white_stars_to_the_peak() {
        let (plain, top) = star_curve(5000, 0, None);
        let gain = 243.0_f64;
        for x in [0.0_f64, 0.001, 0.01, 0.2, 1.0] {
            let expected = (gain * x / (1.0 + (gain - 1.0) * x)) as f32;
            assert!((plain(x) - expected).abs() < 1e-6, "{x}");
        }
        assert_eq!(top, 1.0);
        let (hdr, peak) = star_curve(5000, 0, Some((750, 2000)));
        assert!((peak - 1.8248).abs() < 1e-3, "{peak}");
        assert!((hdr(1.0) - peak).abs() < 1e-4, "{}", hdr(1.0));
        // A star core the curve draws at 0.96 is well above white.
        assert!(plain(0.1) > 0.95 && hdr(0.1) > 1.4, "{}", hdr(0.1));
        // Below the start nothing changes, and the curve rises throughout.
        assert_eq!(hdr(0.005), plain(0.005));
        let mut last = 0.0;
        for step in 0..=1000 {
            let value = hdr(f64::from(step) / 1000.0);
            assert!(value >= last, "{step}");
            last = value;
        }
        // A lower start takes more of a star's glow above white.
        let (lower, _) = star_curve(5000, 0, Some((400, 2000)));
        assert!(lower(0.02) > hdr(0.02));
    }

    #[test]
    fn reduced_stars_shrink_and_keep_their_colors() {
        // A round star in red, 0.6 as bright in green.
        let (width, height) = (31, 31);
        let red: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = ((at % width) as f32 - 15.0, (at / width) as f32 - 15.0);
                0.9 * (-(x * x + y * y) / 18.0).exp()
            })
            .collect();
        let green: Vec<f32> = red.iter().map(|value| value * 0.6).collect();
        let lit = |plane: &[f32]| plane.iter().filter(|value| **value > 0.1).count();
        assert_eq!(reduce_stars(&red, &red, width, height, 0), red);
        let half = reduce_stars(&red, &red, width, height, 500);
        let full = reduce_stars(&red, &red, width, height, 1000);
        assert!(lit(&full) < lit(&half) && lit(&half) < lit(&red));
        let full_green = reduce_stars(&green, &red, width, height, 1000);
        for (red, green) in full.iter().zip(&full_green) {
            if *red > 1e-3 {
                assert!((green / red - 0.6).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn a_level_is_the_mean_of_the_two_by_two_beneath() {
        let samples = [1.0, 3.0, 5.0, 2.0, 4.0, 6.0, f32::NAN, f32::NAN, 9.0];
        let (width, height, half) = halve(&samples, 3, 3);
        assert_eq!((width, height), (2, 2));
        assert_eq!(half[0], 2.5);
        assert_eq!(half[1], 5.5);
        assert!(half[2].is_nan());
        assert_eq!(half[3], 9.0);
    }
}
