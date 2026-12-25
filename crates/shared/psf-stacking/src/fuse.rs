//! One stack from the stacks of several telescopes.
//!
//! A filter's lights from two telescopes or cameras do not belong in one
//! stack: their pixels differ in size, and a stack weights its frames as
//! frames of one instrument. Each telescope's lights are stacked on their
//! own, and [`fuse_stacks`] makes the filter's stack from those stacks with
//! Seiza's fusion ([`seiza_stacking::fuse`]): their mean, each weighted by
//! its point-source signal to noise, so a sharp stack counts for more and
//! a noisy one for less.
//!
//! A mosaic is deeper in the panels with more frames. The maps PSF Guard
//! keeps beside a stack ([`StackMaps`]) record how deep it is from place to
//! place, and the stack counts for more where it is deeper. A stack without
//! maps, as from another program, counts the same everywhere.
//!
//! Fusion places each stack on the sky to a fraction of a pixel, so each
//! stack is plate solved with its optics' distortion first, which needs the
//! star catalog. Every filter of a picture is placed on one canvas
//! ([`SharedCanvas`]): the frame of one telescope, or all the sky the stacks
//! show. A filter with one stack is placed on it too, without a fusion. The
//! result has the levels and headers of one of its stacks.

use crate::concurrency::{self, ComputePool, Priority, Stop, WorkerPolicy};
use crate::stacking::maps::{
    read_stack_maps, stack_maps_path_beside, write_stack_maps, StackMaps, STACK_MAPS_VERSION,
};
use psf_studio_core::calibration::{solve_stack_with_distortion, PointingHint, StackSolution};
use seiza_stacking::{
    FusionError, FusionInput, FusionOptions, FusionPrepareOptions, FusionWarningKind,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod canvas;
pub use canvas::{Canvas, Cover, SharedCanvas};

/// Bumped when a fused stack would come out different from the same
/// stacks, so every stack is fused again.
const REVISION: u32 = 3;

/// What a fused stack was made with: Seiza's stacking output and this
/// module's revision. A stack fused with another value is fused again.
pub fn made_with() -> String {
    format!(
        "{}+{REVISION}",
        crate::hosted::SEIZA_STACKING_OUTPUT_VERSION
    )
}

/// What a caller knows about the lights of a stack that the stack's own
/// header may not record. The fused file's header repeats it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PartLights {
    pub telescope: Option<String>,
    /// The total exposure.
    pub exposure_seconds: Option<f64>,
}

/// One telescope's stack of a filter.
#[derive(Debug, Clone, PartialEq)]
pub struct StackPart {
    /// The stack, a FITS or XISF file.
    pub path: PathBuf,
    /// What a person calls the telescope or camera, for the sentences about
    /// the fusion.
    pub label: String,
    /// Where the stack points and its pixel scale, when the caller knows
    /// them: a stack's own header often does not record them.
    pub hint: PointingHint,
    pub lights: PartLights,
    /// The stack's plate solution with its distortion, when the caller has
    /// one of these pixels. `None` solves the stack.
    pub solution: Option<StackSolution>,
}

/// How [`fuse_stacks`] works.
#[derive(Debug, Clone, Copy, Default)]
pub struct FuseOptions<'a> {
    /// The folder with the star catalog and the blind index, or `None` for
    /// Seiza's standard places.
    pub catalogs: Option<&'a Path>,
    /// The picture's canvas. `None` is the frame of the part with the
    /// finest pixels, so no part loses detail to the canvas.
    pub canvas: Option<&'a SharedCanvas>,
    /// The workers to compute with, when the caller leased them. `None`
    /// takes what a person's own work on this computer gets.
    pub workers: Option<usize>,
}

impl FuseOptions<'_> {
    /// A pool to work on the stack at `path` with.
    fn pool(&self, path: &Path) -> Result<ComputePool, String> {
        let workers = self.workers.unwrap_or_else(|| {
            concurrency::plan_workers(
                None,
                &WorkerPolicy::default(),
                Priority::Interactive,
                concurrency::probe_frame_pixels(path),
            )
            .workers
        });
        ComputePool::take("fuse-stacks", workers).map_err(|error| error.to_string())
    }
}

/// What one part gave a fused stack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FusedPart {
    pub label: String,
    /// Its share of the whole stack, 0 to 1: how much it counts for at each
    /// place, averaged over the stack. It counts how much of the sky the
    /// part covers and how deep it is there.
    pub share: f64,
    /// How wide its stars are, in arcseconds. `None` for a stack that was
    /// placed on the canvas without a fusion, which measures them.
    #[serde(default)]
    pub star_width_arcsec: Option<f64>,
    /// Its pixel scale, in arcseconds per pixel.
    pub scale_arcsec: f64,
    /// The share of the fused stack it does not cover, or covers with
    /// clipped stars: there the stack is made of the other parts.
    pub missing: f64,
}

/// How a fused stack was made, or one stack placed on a picture's canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fused {
    /// The part whose levels and headers the stack has, by its place among
    /// the parts.
    pub grid: usize,
    /// The canvas the stack is on. `None` in a record from before pictures
    /// had one: the stack is then on the pixels of the part at `grid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<SharedCanvas>,
    /// Stars the parts' star widths and positions were measured on.
    pub stars: usize,
    pub parts: Vec<FusedPart>,
    /// Sentences a person should read about the result.
    pub notes: Vec<String>,
}

impl Fused {
    /// One sentence for a list of notes: which parts made the stack and
    /// what each counts for, or where a single stack was placed.
    pub fn sentence(&self) -> String {
        let place = match &self.canvas {
            Some(canvas) => canvas.place(),
            None => format!("on the pixels of {}", self.parts[self.grid].label),
        };
        if let [part] = self.parts.as_slice() {
            return format!("The stack of {} was placed {place}.", part.label);
        }
        let parts: Vec<String> = self
            .parts
            .iter()
            .map(|part| format!("{} {:.0}%", part.label, part.share * 100.0))
            .collect();
        format!(
            "Fused from {} stacks, weighted by sharpness and noise: {}. It is {place}.",
            self.parts.len(),
            parts.join(", "),
        )
    }
}

/// Memory fusion holds for each pixel of each part and channel, for each
/// pixel of a part with a map of its depth, and for each pixel of the
/// result, as [`seiza_stacking::fuse`] documents it.
const BYTES_PER_PART_SAMPLE: u64 = 16;
const BYTES_PER_PART_DEPTH: u64 = 8;
const BYTES_PER_PIXEL: u64 = 40;

fn bytes_per_pixel(parts: usize, channels: usize) -> u64 {
    (BYTES_PER_PART_SAMPLE * channels as u64 + BYTES_PER_PART_DEPTH) * parts as u64
        + BYTES_PER_PIXEL
}

/// The most pixels a canvas may have for `parts` stacks of `channels`
/// channels to be fused on it with the memory that is free now, and some of
/// it left over. `None` when the free memory is not known.
pub fn largest_canvas(parts: usize, channels: usize) -> Option<u64> {
    let free = concurrency::available_memory_bytes()?;
    Some(free / 5 * 3 / bytes_per_pixel(parts, channels))
}

/// Whether the star catalog that plate solving needs is installed, in the
/// folder `catalogs` or, with `None`, in Seiza's standard places.
pub fn star_catalog_installed(catalogs: Option<&Path>) -> bool {
    seiza::data_paths::star_data(catalogs).is_ok()
}

/// Plate solves `part` when it has no solution yet.
pub fn solve_part(
    part: &mut StackPart,
    options: &FuseOptions,
    progress: &mut (dyn FnMut(String) + Send),
) -> Result<(), String> {
    if part.solution.is_some() {
        return Ok(());
    }
    progress(format!("plate solving the stack of {}", part.label));
    let pool = options.pool(&part.path)?;
    let solved = pool
        .install(|| solve_stack_with_distortion(&part.path, part.hint, options.catalogs))
        .map_err(|error| {
            format!(
                "The stack of {} could not be plate solved, which placing it with the others needs: {error}",
                part.label
            )
        })?;
    part.solution = Some(solved);
    Ok(())
}

/// Fuse `parts`, the stacks of one filter from different telescopes, into
/// the stack at `output`. A single part is placed on the canvas without a
/// fusion. `progress` hears what is being done. `None` when the work was
/// stopped; nothing is written then.
///
/// Each part without a solution is plate solved on its own pixels, with
/// `hint` when its header does not record where it points. The error is a
/// sentence for a person: which stack could not be solved, that the star
/// catalog is missing, or why Seiza could not fuse the stacks.
pub fn fuse_stacks(
    parts: &[StackPart],
    output: &Path,
    options: &FuseOptions,
    stop: &Stop,
    progress: &mut (dyn FnMut(String) + Send),
) -> Result<Option<Fused>, String> {
    if parts.is_empty() {
        return Err("There are no stacks to fuse".to_string());
    }
    let mut parts = parts.to_vec();
    for part in &mut parts {
        if stop.requested() {
            return Ok(None);
        }
        solve_part(part, options, progress)?;
    }
    let parts = parts.as_slice();
    let solutions: Vec<&StackSolution> = parts
        .iter()
        .map(|part| part.solution.as_ref().expect("every part is solved"))
        .collect();
    let laid_out;
    let shared = match options.canvas {
        Some(canvas) => canvas,
        None => {
            laid_out = SharedCanvas::lay_out(
                &parts.iter().collect::<Vec<_>>(),
                Cover::OneFrame,
                None,
                None,
            )?;
            &laid_out
        }
    };
    // The telescope whose frame or scale the picture has gives its levels,
    // so they stay as they were when another telescope's stack is added.
    let grid = parts
        .iter()
        .position(|part| part.label == shared.telescope)
        .unwrap_or_else(|| {
            canvas::finest(
                &solutions
                    .iter()
                    .map(|solved| solved.wcs.scale_arcsec_per_px())
                    .collect::<Vec<_>>(),
            )
        });
    let on = shared.canvas.wcs();
    let (width, height) = (shared.canvas.width as usize, shared.canvas.height as usize);
    let shown: Vec<f64> = solutions
        .iter()
        .map(|solved| shared.canvas.shows(solved))
        .collect();
    if let Some(outside) = shown.iter().position(|shown| *shown <= 0.0) {
        return Err(format!(
            "The stack of {} shows no part of the sky the picture covers, which is {}",
            parts[outside].label,
            shared.place()
        ));
    }

    let pool = options.pool(&parts[0].path)?;
    let mut inputs = Vec::with_capacity(parts.len());
    let mut placed = None;
    let mut headers = Vec::new();
    let mut frames = FrameCounts::default();
    let mut sources = Vec::with_capacity(parts.len());
    let mut maps = Vec::with_capacity(parts.len());
    for (index, (part, solved)) in parts.iter().zip(&solutions).enumerate() {
        if stop.requested() {
            return Ok(None);
        }
        progress(format!("placing the stack of {}", part.label));
        let frame = crate::image_io::open_linear_frame(&part.path)
            .map_err(|error| format!("Reading the stack of {}: {error}", part.label))?;
        if index == 0 {
            let needed = shared
                .canvas
                .pixels()
                .saturating_mul(bytes_per_pixel(parts.len(), frame.image.channels));
            if let Some(free) = concurrency::available_memory_bytes()
                && needed > free
            {
                return Err(format!(
                    "Fusing these stacks needs about {:.0} GB of memory, and {:.0} GB is free. \
                     Close other programs and stack again",
                    needed as f64 / 1e9,
                    free as f64 / 1e9
                ));
            }
        }
        frames.add(&frame.headers);
        sources.push(Source::of(&frame.headers));
        if index == grid {
            headers = frame.headers;
        }
        let part_maps = maps_of(&part.path, (frame.image.width, frame.image.height));
        let depth = part_maps.as_ref().and_then(StackMaps::depth);
        maps.push(part_maps);
        let prepare = FusionPrepareOptions {
            depth: depth.as_ref(),
            ..FusionPrepareOptions::default()
        };
        if parts.len() == 1 {
            let image = pool
                .install(|| {
                    seiza_stacking::reproject(
                        &frame.image,
                        &solved.wcs,
                        &on,
                        width,
                        height,
                        &seiza_stacking::ReprojectOptions {
                            interpolation: prepare.interpolation,
                            ..seiza_stacking::ReprojectOptions::default()
                        },
                    )
                })
                .map_err(|error| format!("Placing the stack of {}: {error}", part.label))?;
            placed = Some(image.image);
            break;
        }
        let input = pool
            .install(|| {
                FusionInput::prepare(&frame.image, &solved.wcs, &on, width, height, &prepare)
            })
            .map_err(|error| could_not_fuse(parts, &error))?;
        inputs.push(input);
    }
    if stop.requested() {
        return Ok(None);
    }

    let mut notes: Vec<String> = parts
        .iter()
        .zip(&shown)
        .filter(|(_, shown)| shared.cover == Cover::AllSky && **shown < 0.98)
        .map(|(part, _)| {
            format!(
                "{}: part of its sky is outside the picture, which keeps the canvas it was \
                 first laid out on.",
                part.label
            )
        })
        .collect();
    let (image, stars, fused_parts) = match placed {
        Some(image) => {
            let empty = image
                .data
                .chunks(image.channels)
                .filter(|pixel| !pixel[0].is_finite())
                .count();
            let part = FusedPart {
                label: parts[0].label.clone(),
                share: 1.0,
                star_width_arcsec: None,
                scale_arcsec: solutions[0].wcs.scale_arcsec_per_px(),
                missing: empty as f64 / (width * height) as f64,
            };
            (image, 0, vec![part])
        }
        None => {
            progress(format!("fusing {} stacks", parts.len()));
            let fusion = pool
                .install(|| {
                    seiza_stacking::fuse(
                        &inputs,
                        &FusionOptions {
                            reference: grid,
                            ..FusionOptions::default()
                        },
                    )
                })
                .map_err(|error| could_not_fuse(parts, &error))?;
            drop(inputs);
            notes.extend(warnings(parts, &fusion.report));
            let fused_parts = shares(parts, &fusion.report, on.scale_arcsec_per_px());
            (fusion.image, fusion.report.stars, fused_parts)
        }
    };
    if stop.requested() {
        return Ok(None);
    }

    let mut cards = vec![seiza_fits::WriteHeaderCard::new(
        "FUSEDN",
        seiza_fits::HeaderValue::Integer(parts.len() as i64),
    )
    .with_comment("stacks of different telescopes fused")];
    // What tells a picture's channels that they need no registration.
    cards.push(
        seiza_fits::WriteHeaderCard::new(
            psf_studio_core::shared_canvas::CANVAS_CARD,
            seiza_fits::HeaderValue::String(shared.id()),
        )
        .with_comment("canvas shared by the filters"),
    );
    cards.extend(frames.cards(parts.len()));
    for (at, (part, source)) in fused_parts.iter().zip(&sources).enumerate().take(99) {
        cards.extend(source.cards(at + 1, part, &parts[at].lights));
    }
    cards.extend(pointing_cards(&on, width, height));
    // The canvas's own solution, in place of the one a stack's header has
    // for its own pixels.
    cards.extend(on.fits_header_cards().into_iter().map(|(key, value)| {
        seiza_fits::WriteHeaderCard::new(
            key,
            match value {
                seiza::FitsCardValue::Text(text) => seiza_fits::HeaderValue::String(text.into()),
                seiza::FitsCardValue::Integer(number) => {
                    seiza_fits::HeaderValue::Integer(i64::from(number))
                }
                seiza::FitsCardValue::Number(number) => seiza_fits::HeaderValue::Float(number),
            },
        )
    }));
    let temporary = output.with_extension("fusing.fits");
    seiza_stacking::write_processed_image_fits_f32(&temporary, &image, &headers, &cards)
        .map_err(|error| format!("Writing the fused stack: {error}"))?;
    // The maps go first, so the stack is never beside those of an earlier
    // one.
    let maps = maps_on(&shared.canvas, &solutions, &maps);
    write_stack_maps(&stack_maps_path_beside(output), maps.as_ref())?;
    std::fs::rename(&temporary, output)
        .map_err(|error| format!("Writing {}: {error}", output.display()))?;
    Ok(Some(Fused {
        grid,
        canvas: Some(shared.clone()),
        stars,
        parts: fused_parts,
        notes,
    }))
}

/// Where the canvas is and its scale, in the cards every plate solver
/// starts from.
fn pointing_cards(
    canvas: &seiza::Wcs,
    width: usize,
    height: usize,
) -> [seiza_fits::WriteHeaderCard; 3] {
    let (ra, dec) = canvas.pixel_to_world((width as f64 - 1.0) / 2.0, (height as f64 - 1.0) / 2.0);
    [
        ("RA", ra, "[deg] center of the canvas"),
        ("DEC", dec, "[deg] center of the canvas"),
        (
            "PIXSCALE",
            canvas.scale_arcsec_per_px(),
            "[arcsec/px] scale of the canvas",
        ),
    ]
    .map(|(key, value, comment)| {
        seiza_fits::WriteHeaderCard::new(key, seiza_fits::HeaderValue::Float(value))
            .with_comment(comment)
    })
}

/// The maps kept beside the stack at `path`, when it has them and they are
/// of its `size`, the stack's width and height. A stack is fused without
/// maps that cannot be read, as one that never had them is.
fn maps_of(path: &Path, size: (usize, usize)) -> Option<StackMaps> {
    read_stack_maps(&stack_maps_path_beside(path))
        .inspect_err(|error| tracing::warn!("Fusing without a stack's maps: {error}"))
        .ok()
        .flatten()
        .filter(|maps| (maps.stack_width, maps.stack_height) == size)
}

/// The maps of a stack made on `canvas` from stacks with these `solutions`
/// and `maps`: at each place, the frames of all of them that reached it.
/// `None` unless every stack has maps. The rejections are left out unless
/// every stack counted them. The frames' weights are, always: each stack
/// has them relative to a frame of its own.
fn maps_on(
    canvas: &Canvas,
    solutions: &[&StackSolution],
    maps: &[Option<StackMaps>],
) -> Option<StackMaps> {
    const CELLS: usize = 128;
    let maps: Vec<&StackMaps> = maps.iter().map(Option::as_ref).collect::<Option<_>>()?;
    let channels = maps.first()?.channels;
    if maps.iter().any(|maps| maps.channels != channels) {
        return None;
    }
    let (canvas_width, canvas_height) = (canvas.width as usize, canvas.height as usize);
    let (width, height) = (canvas_width.min(CELLS), canvas_height.min(CELLS));
    let mut coverage = vec![0.0_f32; width * height * channels];
    let mut rejected = maps
        .iter()
        .all(|maps| maps.rejected.is_some())
        .then(|| coverage.clone());
    let wcs = canvas.wcs();
    for row in 0..height {
        for column in 0..width {
            // The canvas's pixel at the cell's centre. Pixels count from 0
            // with centres on whole numbers.
            let x = (column as f64 + 0.5) * canvas_width as f64 / width as f64 - 0.5;
            let y = (row as f64 + 0.5) * canvas_height as f64 / height as f64 - 0.5;
            let (ra, dec) = wcs.pixel_to_world(x, y);
            let to = (row * width + column) * channels;
            for (maps, solved) in maps.iter().zip(solutions) {
                let Some((x, y)) = solved.wcs.world_to_pixel(ra, dec) else {
                    continue;
                };
                let across = (x + 0.5) / f64::from(solved.width);
                let down = (y + 0.5) / f64::from(solved.height);
                if !(0.0..1.0).contains(&across) || !(0.0..1.0).contains(&down) {
                    continue;
                }
                let from = ((down * maps.height as f64) as usize * maps.width
                    + (across * maps.width as f64) as usize)
                    * channels;
                for channel in 0..channels {
                    coverage[to + channel] += maps.coverage[from + channel];
                    if let (Some(sums), Some(part)) = (&mut rejected, &maps.rejected) {
                        sums[to + channel] += part[from + channel];
                    }
                }
            }
        }
    }
    Some(StackMaps {
        version: STACK_MAPS_VERSION,
        stack_width: canvas_width,
        stack_height: canvas_height,
        width,
        height,
        channels,
        accepted_frames: maps.iter().map(|maps| maps.accepted_frames).sum(),
        coverage,
        rejected,
        weight: None,
    })
}

/// What each of `parts` gave a fusion on a canvas with pixels of `scale`
/// arcseconds.
fn shares(
    parts: &[StackPart],
    report: &seiza_stacking::FusionReport,
    scale: f64,
) -> Vec<FusedPart> {
    let mean = |values: &[f64]| values.iter().sum::<f64>() / values.len().max(1) as f64;
    parts
        .iter()
        .zip(&report.inputs)
        .map(|(part, input)| FusedPart {
            label: part.label.clone(),
            share: mean(&input.share),
            star_width_arcsec: Some(mean(&input.fwhm) * scale),
            scale_arcsec: part
                .solution
                .as_ref()
                .map_or(0.0, |solved| solved.wcs.scale_arcsec_per_px()),
            missing: input.filled,
        })
        .collect()
}

/// What a fusion warned of, as sentences for a person.
fn warnings(parts: &[StackPart], report: &seiza_stacking::FusionReport) -> Vec<String> {
    report
        .warnings
        .iter()
        .filter_map(|warning| {
            let label = &parts.get(warning.input?)?.label;
            Some(match warning.kind {
                FusionWarningKind::Undersampled => format!(
                    "{label}: its stars are {:.1} of its own pixels wide, under 2, so its finest \
                     detail is not resolved. Drizzle may recover it.",
                    warning.value
                ),
                FusionWarningKind::Misregistered => format!(
                    "{label}: its stars lie up to {:.1} pixels from the other stacks' in places, \
                     which its plate solution does not explain. Stars may be soft where the \
                     stacks disagree.",
                    warning.value
                ),
                FusionWarningKind::FewStars if warning.value == 0.0 => format!(
                    "{label}: it shares too few stars with the other stacks to line them up on \
                     stars, so its place comes from its plate solution alone."
                ),
                FusionWarningKind::FewStars => format!(
                    "{label}: its star width and position were measured on only {:.0} stars.",
                    warning.value
                ),
            })
        })
        .collect()
}

/// Why Seiza could not fuse `parts`, as a sentence that says which
/// telescope's stack it concerns where Seiza gives its number.
fn could_not_fuse(parts: &[StackPart], error: &FusionError) -> String {
    let of = |input: usize| {
        parts
            .get(input)
            .map_or_else(|| format!("stack {}", input + 1), |part| part.label.clone())
    };
    match error {
        FusionError::PsfStars { input, stars } => format!(
            "The stacks could not be fused: the stack of {} has only {stars} unclipped \
             stars, too few to measure how sharp it is",
            of(*input)
        ),
        FusionError::LevelMatch { input, .. } | FusionError::UncertainLevels { input, .. } => {
            format!(
                "The stacks could not be fused: the brightness of the stack of {} could not \
                 be matched to the others. The stacks may not show the same part of the sky",
                of(*input)
            )
        }
        FusionError::Shape { input } | FusionError::Channels { input, .. } => format!(
            "The stacks could not be fused: the stack of {} is color and another is not, \
             or the other way round",
            of(*input)
        ),
        other => format!("The stacks could not be fused: {other}"),
    }
}

/// What a stack's header records about where it came from.
struct Source {
    telescope: Option<String>,
    camera: Option<String>,
    frames: Option<i64>,
}

impl Source {
    fn of(headers: &[(String, seiza_fits::HeaderValue)]) -> Self {
        let value = |key: &str| {
            headers
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value)
        };
        let text = |key: &str| {
            value(key)
                .and_then(|value| value.as_str())
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
        };
        Self {
            telescope: text("TELESCOP"),
            camera: text("INSTRUME"),
            frames: value("STACKCNT")
                .and_then(|value| value.as_f64())
                .map(|frames| frames as i64),
        }
    }

    /// The cards that describe this source in the fused stack's header.
    /// `number` counts the sources from 1.
    fn cards(
        &self,
        number: usize,
        part: &FusedPart,
        lights: &PartLights,
    ) -> Vec<seiza_fits::WriteHeaderCard> {
        use seiza_fits::{HeaderValue, WriteHeaderCard};
        let telescope = lights.telescope.as_ref().or(self.telescope.as_ref());
        let mut cards = vec![
            WriteHeaderCard::new(
                format!("FUSED{number}"),
                HeaderValue::String(header_text(&part.label)),
            ),
            WriteHeaderCard::new(format!("FUSW{number}"), HeaderValue::Float(part.share))
                .with_comment("share of the fused stack, 0 to 1"),
        ];
        for (key, text) in [("FUSTEL", telescope), ("FUSCAM", self.camera.as_ref())] {
            if let Some(text) = text {
                cards.push(WriteHeaderCard::new(
                    format!("{key}{number}"),
                    HeaderValue::String(header_text(text)),
                ));
            }
        }
        if let Some(frames) = self.frames {
            cards.push(
                WriteHeaderCard::new(format!("FUSN{number}"), HeaderValue::Integer(frames))
                    .with_comment("accepted input frames of this stack"),
            );
        }
        if let Some(seconds) = lights.exposure_seconds {
            cards.push(
                WriteHeaderCard::new(format!("FUSEXP{number}"), HeaderValue::Float(seconds))
                    .with_comment("[s] total exposure of this stack"),
            );
        }
        cards
    }
}

/// `text` as a FITS header can hold it: ASCII, in one card.
fn header_text(text: &str) -> String {
    const LONGEST: usize = 60;
    text.chars()
        .map(|letter| match letter {
            '×' => 'x',
            '·' => '-',
            letter if letter.is_ascii() && !letter.is_ascii_control() => letter,
            _ => '?',
        })
        .take(LONGEST)
        .collect()
}

/// The frames in the parts' stacks, from the counts each stack's header
/// records.
#[derive(Default)]
struct FrameCounts {
    accepted: i64,
    rejected: i64,
    /// Parts whose header records both counts.
    counted: usize,
}

impl FrameCounts {
    fn add(&mut self, headers: &[(String, seiza_fits::HeaderValue)]) {
        let count = |key: &str| {
            headers
                .iter()
                .find(|(name, _)| name == key)
                .and_then(|(_, value)| value.as_f64())
                .map(|value| value as i64)
        };
        if let (Some(accepted), Some(rejected)) = (count("STACKCNT"), count("STACKREJ")) {
            self.accepted += accepted;
            self.rejected += rejected;
            self.counted += 1;
        }
    }

    /// The fused stack's frame counts, when every one of its `parts`
    /// recorded its own.
    fn cards(&self, parts: usize) -> Vec<seiza_fits::WriteHeaderCard> {
        if self.counted != parts {
            return Vec::new();
        }
        vec![
            seiza_fits::WriteHeaderCard::new(
                "STACKCNT",
                seiza_fits::HeaderValue::Integer(self.accepted),
            )
            .with_comment("accepted input frames of every fused stack"),
            seiza_fits::WriteHeaderCard::new(
                "STACKREJ",
                seiza_fits::HeaderValue::Integer(self.rejected),
            )
            .with_comment("rejected input frames of every fused stack"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fusion_is_summed_up_in_one_sentence() {
        let part = |label: &str, share: f64| FusedPart {
            label: label.to_string(),
            share,
            star_width_arcsec: Some(2.5),
            scale_arcsec: 1.0,
            missing: 0.0,
        };
        let mut fused = Fused {
            grid: 1,
            canvas: None,
            stars: 120,
            parts: vec![part("Refractor", 0.38), part("Reflector", 0.62)],
            notes: Vec::new(),
        };
        assert_eq!(
            fused.sentence(),
            "Fused from 2 stacks, weighted by sharpness and noise: Refractor 38%, Reflector 62%. \
             It is on the pixels of Reflector."
        );
        fused.parts.truncate(1);
        fused.grid = 0;
        assert_eq!(
            fused.sentence(),
            "The stack of Refractor was placed on the pixels of Refractor."
        );
    }

    #[test]
    fn a_telescope_s_label_fits_a_header() {
        assert_eq!(
            header_text("Scope with Kamera №2, 6000 × 4000 pixels"),
            "Scope with Kamera ?2, 6000 x 4000 pixels"
        );
        assert_eq!(header_text(&"long ".repeat(30)).len(), 60);
    }

    /// A record from before pictures had a canvas is still read: it gives
    /// the telescope whose pixels the picture stays on.
    #[test]
    fn a_record_without_a_canvas_is_read() {
        let record = r#"{"grid":1,"stars":9,"parts":[
            {"label":"A","share":0.4,"star_width_arcsec":2.0,"scale_arcsec":1.5,"missing":0.0},
            {"label":"B","share":0.6,"star_width_arcsec":2.0,"scale_arcsec":1.0,"missing":0.0}
        ],"notes":[]}"#;
        let fused: Fused = serde_json::from_str(record).unwrap();
        assert_eq!((fused.grid, fused.canvas), (1, None));
    }

    /// A stack of a field of stars and a faint cloud as a telescope with
    /// `scale` arcseconds per pixel sees it: `size` pixels a side, stars
    /// `star_width` arcseconds wide, and `sigma` of noise. It points `east`
    /// arcseconds from the middle of the field.
    fn stack_of(
        path: &Path,
        east: f64,
        size: usize,
        scale: f64,
        star_width: f64,
        sigma: f64,
        seed: u64,
    ) -> StackSolution {
        // The field is laid out on a telescope with 1 arcsecond pixels.
        let field =
            seiza::Wcs::from_center_scale_rotation((83.0, 22.0), (159.5, 159.5), 1.0, 0.0, false);
        let middle = (size as f64 - 1.0) / 2.0;
        let wcs = seiza::Wcs::from_center_scale_rotation(
            field.pixel_to_world(159.5 + east, 159.5),
            (middle, middle),
            scale,
            0.0,
            false,
        );
        let mut data = vec![100.0_f32; size * size];
        let mut add = |x0: f64, y0: f64, spread: f64, flux: f64| {
            let reach = (6.0 * spread).ceil() as isize;
            let (cx, cy) = (x0.round() as isize, y0.round() as isize);
            let level = flux / (2.0 * std::f64::consts::PI * spread * spread);
            for y in (cy - reach).max(0)..(cy + reach + 1).min(size as isize) {
                for x in (cx - reach).max(0)..(cx + reach + 1).min(size as isize) {
                    let r2 = (x as f64 - x0).powi(2) + (y as f64 - y0).powi(2);
                    data[y as usize * size + x as usize] +=
                        (level * (-r2 / (2.0 * spread * spread)).exp()) as f32;
                }
            }
        };
        let star_spread = star_width / scale / 2.354_820_045;
        for row in 0..6 {
            // More columns than one stack shows, for stacks pointed apart.
            for column in 0..16 {
                let star = row * 6 + column;
                let (ra, dec) = field.pixel_to_world(
                    50.0 + 44.0 * column as f64 + 0.37 * (star % 3) as f64,
                    50.0 + 44.0 * row as f64 + 0.21 * (star % 4) as f64,
                );
                let (x, y) = wcs.world_to_pixel(ra, dec).unwrap();
                // Flux in a star is the same on any pixel size.
                let flux = 3.0e3 * 100.0_f64.powf(((star * 17) % 36) as f64 / 35.0);
                add(x, y, star_spread, flux);
            }
        }
        let (ra, dec) = field.pixel_to_world(200.0, 150.0);
        let (x, y) = wcs.world_to_pixel(ra, dec).unwrap();
        add(x, y, (40.0 / scale).hypot(star_spread), 5.0e5);
        for (at, sample) in data.iter_mut().enumerate() {
            *sample += (sigma * crate::test_support::noise(at % size, at / size, seed)) as f32;
        }
        let image = seiza_stacking::LinearImage::new(size, size, 1, data).unwrap();
        let counts = [
            seiza_fits::WriteHeaderCard::new("STACKCNT", seiza_fits::HeaderValue::Integer(10)),
            seiza_fits::WriteHeaderCard::new("STACKREJ", seiza_fits::HeaderValue::Integer(1)),
        ];
        seiza_stacking::write_linear_image_fits_f32(path, &image, &[], &counts).unwrap();
        StackSolution {
            wcs,
            width: size as u32,
            height: size as u32,
        }
    }

    #[test]
    fn the_stacks_of_two_telescopes_are_fused_on_the_finer_one_s_pixels() {
        let folder = tempfile::tempdir().unwrap();
        let part = |label: &str, size, scale, star_width, sigma, seed| {
            let path = folder.path().join(format!("{label}.fits"));
            let solution = stack_of(&path, 0.0, size, scale, star_width, sigma, seed);
            StackPart {
                lights: Default::default(),
                path,
                label: label.to_string(),
                hint: PointingHint::default(),
                solution: Some(solution),
            }
        };
        // A long telescope with fine pixels and a noisy stack, and a short
        // one with coarse pixels, broader stars and a deep stack.
        let mut parts = [
            part("Reflector", 320, 1.0, 3.0, 6.0, 11),
            part("Refractor", 200, 1.6, 4.0, 1.5, 12),
        ];
        parts[1].lights = PartLights {
            telescope: Some("80 mm · f/6".into()),
            exposure_seconds: Some(3600.0),
        };
        let output = folder.path().join("fused.fits");
        let mut said = Vec::new();
        let fused = fuse_stacks(
            &parts,
            &output,
            &FuseOptions::default(),
            &Stop::new(),
            &mut |doing| said.push(doing),
        )
        .unwrap()
        .unwrap();
        assert_eq!(fused.grid, 0, "the finer pixels are the grid");
        assert!(fused.stars >= 10, "{fused:?}");
        let shares: f64 = fused.parts.iter().map(|part| part.share).sum();
        assert!((shares - 1.0).abs() < 1e-6, "{fused:?}");
        // The deep stack counts for more, though its stars are broader.
        assert!(fused.parts[1].share > fused.parts[0].share, "{fused:?}");
        assert!(
            (fused.parts[0].star_width_arcsec.unwrap() - 3.0).abs() < 0.5,
            "{fused:?}"
        );
        assert!(
            (fused.parts[1].star_width_arcsec.unwrap() - 4.0).abs() < 0.6,
            "{fused:?}"
        );
        assert!((fused.parts[1].scale_arcsec - 1.6).abs() < 1e-6);
        assert!(
            said.iter().any(|doing| doing == "fusing 2 stacks"),
            "{said:?}"
        );

        // The fused stack is on the reflector's pixels, with every frame
        // of both stacks counted, and is cleaner than the reflector's.
        let read = crate::image_io::open_linear_frame(&output).unwrap();
        assert_eq!((read.image.width, read.image.height), (320, 320));
        let card = |key: &str| {
            read.headers
                .iter()
                .find(|(name, _)| name == key)
                .and_then(|(_, value)| value.as_f64())
        };
        assert_eq!(card("FUSEDN"), Some(2.0));
        assert_eq!(card("STACKCNT"), Some(20.0));
        assert_eq!(card("STACKREJ"), Some(2.0));
        // Each source is listed with its frames and its share.
        let text = |key: &str| {
            read.headers
                .iter()
                .find(|(name, _)| name == key)
                .and_then(|(_, value)| value.as_str().map(|text| text.trim().to_string()))
        };
        assert_eq!(text("FUSED2").as_deref(), Some("Refractor"));
        // The canvas is there for the channels of a color picture.
        assert_eq!(
            psf_studio_core::shared_canvas::canvas_of(&read.headers).map(str::len),
            Some(32)
        );
        // Its solution is the canvas's, whose center a plate solver starts
        // from.
        let canvas = psf_studio_core::shared_canvas::canvas_solution(&output).unwrap();
        let (ra, dec) = canvas.pixel_to_world(159.5, 159.5);
        assert!((card("RA").unwrap() - ra).abs() < 1e-6);
        assert!((card("DEC").unwrap() - dec).abs() < 1e-6);
        assert!((card("PIXSCALE").unwrap() - canvas.scale_arcsec_per_px()).abs() < 1e-6);
        assert!(psf_studio_core::shared_canvas::canvas_solution(&parts[0].path).is_none());
        assert_eq!(card("FUSN2"), Some(10.0));
        // What only the caller knows about the lights is there too.
        assert_eq!(text("FUSTEL2").as_deref(), Some("80 mm - f/6"));
        assert_eq!(card("FUSEXP2"), Some(3600.0));
        assert_eq!(card("FUSEXP1"), None);
        assert!((card("FUSW1").unwrap() + card("FUSW2").unwrap() - 1.0).abs() < 1e-6);
        let alone = crate::image_io::open_linear_frame(&parts[0].path).unwrap();
        let spread = |image: &seiza_stacking::LinearImage| {
            // An empty corner of the field.
            let samples: Vec<f64> = (4..30)
                .flat_map(|y| (4..30).map(move |x| (x, y)))
                .map(|(x, y)| f64::from(image.data[y * image.width + x]))
                .collect();
            let mean = samples.iter().sum::<f64>() / samples.len() as f64;
            (samples.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
        };
        assert!(
            spread(&read.image) < 0.6 * spread(&alone.image),
            "{} against {}",
            spread(&read.image),
            spread(&alone.image)
        );
        // Stacks already fused are not solved, and a stop writes nothing.
        let stopped = Stop::new();
        stopped.request();
        let again = folder.path().join("again.fits");
        assert_eq!(
            fuse_stacks(
                &parts,
                &again,
                &FuseOptions::default(),
                &stopped,
                &mut |_| {}
            ),
            Ok(None)
        );
        assert!(!again.exists());
    }

    /// A stack with maps of its frames counts for more where it has more of
    /// them, and the fused stack has the maps of both.
    #[test]
    fn a_stack_counts_for_more_where_its_maps_have_more_frames() {
        let folder = tempfile::tempdir().unwrap();
        let part = |label: &str, seed| {
            let path = folder.path().join(format!("{label}.fits"));
            let solution = stack_of(&path, 0.0, 320, 1.0, 3.0, 3.0, seed);
            StackPart {
                lights: Default::default(),
                path,
                label: label.to_string(),
                hint: PointingHint::default(),
                solution: Some(solution),
            }
        };
        let parts = [part("Reflector", 41), part("Refractor", 42)];
        let maps = |coverage: [f32; 2]| StackMaps {
            version: STACK_MAPS_VERSION,
            stack_width: 320,
            stack_height: 320,
            width: 2,
            height: 1,
            channels: 1,
            accepted_frames: 20,
            coverage: coverage.to_vec(),
            rejected: None,
            weight: None,
        };
        let output = folder.path().join("fused.fits");
        let fuse = || {
            let options = FuseOptions::default();
            let fused = fuse_stacks(&parts, &output, &options, &Stop::new(), &mut |_| {})
                .unwrap()
                .unwrap();
            let maps = read_stack_maps(&stack_maps_path_beside(&output)).unwrap();
            (fused, maps)
        };
        let keep = |part: &StackPart, coverage| {
            let path = stack_maps_path_beside(&part.path);
            write_stack_maps(&path, Some(&maps(coverage))).unwrap();
        };

        // One stack without maps: the fused stack has none.
        keep(&parts[0], [10.0, 10.0]);
        let (even, none) = fuse();
        assert!(none.is_none());

        // The second is nine times as deep on the right, where its share
        // is higher; the noise measured is that at its median depth.
        keep(&parts[1], [2.0, 18.0]);
        let (uneven, fused_maps) = fuse();
        assert!((even.parts[1].share - uneven.parts[1].share).abs() > 0.005);
        let fused_maps = fused_maps.unwrap();
        assert_eq!(
            (fused_maps.stack_width, fused_maps.width, fused_maps.height),
            (320, 128, 128)
        );
        assert_eq!(fused_maps.accepted_frames, 40);
        assert_eq!(
            (fused_maps.coverage[0], fused_maps.coverage[127]),
            (12.0, 28.0)
        );
        assert!(fused_maps.rejected.is_none() && fused_maps.weight.is_none());

        // Maps of a stack of another size are not this stack's.
        let other = StackMaps {
            stack_width: 640,
            ..maps([2.0, 18.0])
        };
        write_stack_maps(&stack_maps_path_beside(&parts[1].path), Some(&other)).unwrap();
        let (again, none) = fuse();
        assert!(none.is_none());
        assert_eq!(again.parts[1].share, even.parts[1].share);
    }

    #[test]
    fn stacks_with_no_common_field_are_fused_through_one_that_links_them() {
        let folder = tempfile::tempdir().unwrap();
        // Three fields 320 pixels wide in a row: the outer two do not meet.
        let parts = [("Middle", 200.0), ("West", 0.0), ("East", 400.0)].map(|(label, east)| {
            let path = folder.path().join(format!("{label}.fits"));
            let seed = 20 + east as u64;
            let solution = stack_of(&path, east, 320, 1.0, 3.0, 1.5, seed);
            StackPart {
                lights: Default::default(),
                path,
                label: label.to_string(),
                hint: PointingHint::default(),
                solution: Some(solution),
            }
        });
        let fused = fuse_stacks(
            &parts,
            &folder.path().join("fused.fits"),
            &FuseOptions::default(),
            &Stop::new(),
            &mut |_| {},
        )
        .unwrap()
        .unwrap();
        assert_eq!(fused.grid, 0);
        assert!(fused.parts.iter().all(|part| part.share > 0.1), "{fused:?}");
        assert!(fused.parts[1].missing > 0.5, "{fused:?}");
        assert!(fused.parts[2].missing > 0.5, "{fused:?}");
    }

    /// Three stacks in a row on a canvas for all of the sky: the fused stack
    /// shows every star of the field where the canvas's solution puts it,
    /// on one level throughout, and a filter with one stack is placed on
    /// the same pixels.
    #[test]
    fn every_filter_is_placed_on_one_canvas_for_all_of_the_sky() {
        let folder = tempfile::tempdir().unwrap();
        let part = |label: &str, east: f64, scale: f64| {
            let path = folder.path().join(format!("{label}.fits"));
            let size = (320.0 / scale) as usize;
            let solution = stack_of(&path, east, size, scale, 3.0, 1.5, 30 + east as u64);
            StackPart {
                lights: Default::default(),
                path,
                label: label.to_string(),
                hint: PointingHint::default(),
                solution: Some(solution),
            }
        };
        let parts = [
            part("West", 0.0, 1.2),
            part("Middle", 200.0, 1.0),
            part("East", 400.0, 1.2),
        ];
        let canvas =
            SharedCanvas::lay_out(&parts.iter().collect::<Vec<_>>(), Cover::AllSky, None, None)
                .unwrap();
        let options = FuseOptions {
            canvas: Some(&canvas),
            ..FuseOptions::default()
        };
        let field =
            seiza::Wcs::from_center_scale_rotation((83.0, 22.0), (159.5, 159.5), 1.0, 0.0, false);
        let wcs = canvas.canvas.wcs();
        // Where the canvas puts the field's star in `row` and `column`, and
        // where the image has it.
        let star = |image: &seiza_stacking::LinearImage, row: usize, column: usize| {
            let star = row * 6 + column;
            let (ra, dec) = field.pixel_to_world(
                50.0 + 44.0 * column as f64 + 0.37 * (star % 3) as f64,
                50.0 + 44.0 * row as f64 + 0.21 * (star % 4) as f64,
            );
            let (x, y) = wcs.world_to_pixel(ra, dec).unwrap();
            let (left, top) = (x.round() as usize, y.round() as usize);
            let (mut sum, mut at) = (0.0, (0.0, 0.0));
            for y in top - 4..=top + 4 {
                for x in left - 4..=left + 4 {
                    let light = (f64::from(image.data[y * image.width + x]) - 100.0).max(0.0);
                    sum += light;
                    at.0 += light * x as f64;
                    at.1 += light * y as f64;
                }
            }
            (sum, (at.0 / sum - x).hypot(at.1 / sum - y))
        };
        let read = |parts: &[StackPart], name: &str| {
            let output = folder.path().join(name);
            let fused = fuse_stacks(parts, &output, &options, &Stop::new(), &mut |_| {})
                .unwrap()
                .unwrap();
            let read = crate::image_io::open_linear_frame(&output).unwrap();
            assert_eq!(
                (read.image.width, read.image.height),
                (canvas.canvas.width as usize, canvas.canvas.height as usize)
            );
            (fused, read)
        };

        let (fused, together) = read(&parts, "fused.fits");
        assert_eq!(fused.canvas.as_ref(), Some(&canvas));
        assert_eq!(fused.grid, 1, "the finest stack gives the levels");
        assert!(fused.notes.iter().all(|note| !note.contains("outside")));
        for column in [0, 7, 8, 11, 13] {
            for row in 1..5 {
                let (light, off) = star(&together.image, row, column);
                assert!(light > 500.0 && off < 0.35, "{row} {column}: {light} {off}");
            }
        }
        // The header has the canvas's solution, which solves start from.
        let crval = together
            .headers
            .iter()
            .find(|(name, _)| name == "CRVAL1")
            .and_then(|(_, value)| value.as_f64())
            .unwrap();
        assert!((crval - wcs.crval.0).abs() < 1e-9);

        // One telescope's stack of another filter, on the same pixels.
        let (placed, alone) = read(&parts[..1], "placed.fits");
        assert_eq!(placed.parts[0].share, 1.0);
        assert_eq!(placed.parts[0].star_width_arcsec, None);
        assert!((0.4..0.7).contains(&placed.parts[0].missing), "{placed:?}");
        assert!(placed
            .sentence()
            .starts_with("The stack of West was placed on a canvas"));
        for column in [0, 1] {
            let (light, off) = star(&alone.image, 2, column);
            assert!(light > 500.0 && off < 0.35, "{column}: {light} {off}");
        }
        assert!(alone.image.data.iter().any(|sample| sample.is_nan()));

        // A picture that keeps a smaller canvas leaves sky out, and the
        // note says whose.
        let two = [&parts[0], &parts[1]];
        let kept = SharedCanvas::lay_out(&two, Cover::AllSky, None, None).unwrap();
        let fused = fuse_stacks(
            &parts,
            &folder.path().join("kept.fits"),
            &FuseOptions {
                canvas: Some(&kept),
                ..FuseOptions::default()
            },
            &Stop::new(),
            &mut |_| {},
        )
        .unwrap()
        .unwrap();
        assert!(
            fused
                .notes
                .iter()
                .any(|note| note.starts_with("East: part of its sky")),
            "{fused:?}"
        );
    }

    #[test]
    fn a_failed_fusion_says_which_telescope_s_stack_it_concerns() {
        let part = |label: &str| StackPart {
            lights: Default::default(),
            path: PathBuf::from(format!("{label}.fits")),
            label: label.to_string(),
            hint: PointingHint::default(),
            solution: None,
        };
        let parts = [part("Refractor"), part("Reflector")];
        let said = could_not_fuse(&parts, &FusionError::PsfStars { input: 1, stars: 3 });
        assert!(said.contains("the stack of Reflector has only 3"), "{said}");
        assert!(fuse_stacks(
            &[],
            Path::new("fused.fits"),
            &FuseOptions::default(),
            &Stop::new(),
            &mut |_| {}
        )
        .is_err());
    }
}
