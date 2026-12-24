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
//! Fusion places each stack on the sky to a fraction of a pixel, so each
//! stack is plate solved with its optics' distortion first, which needs the
//! star catalog. The fused stack is on the pixels of one of the stacks,
//! its grid, and has that stack's levels and headers.

use crate::concurrency::{self, ComputePool, Priority, Stop, WorkerPolicy};
use psf_studio_core::calibration::{solve_stack_with_distortion, PointingHint, StackSolution};
use seiza_stacking::{
    FusionError, FusionInput, FusionOptions, FusionPrepareOptions, FusionWarningKind,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Bumped when a fused stack would come out different from the same
/// stacks, so every stack is fused again.
const REVISION: u32 = 1;

/// What a fused stack was made with: Seiza's stacking output and this
/// module's revision. A stack fused with another value is fused again.
pub fn made_with() -> String {
    format!(
        "{}+{REVISION}",
        crate::hosted::SEIZA_STACKING_OUTPUT_VERSION
    )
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
    /// The part whose pixels the fused stack is on. `None` is the part
    /// with the finest pixels, so no part loses detail to the grid.
    pub grid: Option<usize>,
}

/// What one part gave a fused stack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FusedPart {
    pub label: String,
    /// Its share of the mean where every part has data, 0 to 1.
    pub share: f64,
    /// How wide its stars are, in arcseconds.
    pub star_width_arcsec: f64,
    /// Its pixel scale, in arcseconds per pixel.
    pub scale_arcsec: f64,
    /// The share of the fused stack it does not cover, or covers with
    /// clipped stars: there the stack is made of the other parts.
    pub missing: f64,
}

/// How a fused stack was made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fused {
    /// The part whose pixels the stack is on, by its place among the parts.
    pub grid: usize,
    /// Stars the parts' star widths and positions were measured on.
    pub stars: usize,
    pub parts: Vec<FusedPart>,
    /// Sentences a person should read about the result.
    pub notes: Vec<String>,
}

impl Fused {
    /// One sentence for a list of notes: which parts made the stack and
    /// what each counts for.
    pub fn sentence(&self) -> String {
        let parts: Vec<String> = self
            .parts
            .iter()
            .map(|part| format!("{} {:.0}%", part.label, part.share * 100.0))
            .collect();
        format!(
            "Fused from {} stacks, weighted by sharpness and noise: {}. It is on the pixels of {}.",
            self.parts.len(),
            parts.join(", "),
            self.parts[self.grid].label
        )
    }
}

/// Memory fusion holds for each pixel of each part and channel, and for
/// each pixel of the result, as [`seiza_stacking::fuse`] documents it.
const BYTES_PER_PART_SAMPLE: u64 = 16;
const BYTES_PER_PIXEL: u64 = 40;

/// Fuse `parts`, the stacks of one filter from different telescopes, into
/// the stack at `output`. `progress` hears what is being done. `None` when
/// the work was stopped; nothing is written then.
///
/// Each part is plate solved on its own pixels, with `hint` when its header
/// does not record where it points. The error is a sentence for a person:
/// which stack could not be solved, that the star catalog is missing, or
/// why Seiza could not fuse the stacks.
pub fn fuse_stacks(
    parts: &[StackPart],
    output: &Path,
    options: &FuseOptions,
    stop: &Stop,
    progress: &mut (dyn FnMut(String) + Send),
) -> Result<Option<Fused>, String> {
    if parts.len() < 2 {
        return Err("Fusing needs the stacks of at least two telescopes".to_string());
    }
    let budget = concurrency::plan_workers(
        None,
        &WorkerPolicy::default(),
        Priority::Interactive,
        concurrency::probe_frame_pixels(&parts[0].path),
    );
    let pool =
        ComputePool::take("fuse-stacks", budget.workers).map_err(|error| error.to_string())?;

    let mut solutions = Vec::with_capacity(parts.len());
    for part in parts {
        if stop.requested() {
            return Ok(None);
        }
        let solved = match &part.solution {
            Some(solution) => solution.clone(),
            None => {
                progress(format!("plate solving the stack of {}", part.label));
                pool.install(|| {
                    solve_stack_with_distortion(&part.path, part.hint, options.catalogs)
                })
                .map_err(|error| {
                    format!(
                        "The stack of {} could not be plate solved, which fusing needs: {error}",
                        part.label
                    )
                })?
            }
        };
        solutions.push(solved);
    }
    let grid = match options.grid {
        Some(grid) if grid < parts.len() => grid,
        _ => finest(
            &solutions
                .iter()
                .map(|solved| solved.wcs.scale_arcsec_per_px())
                .collect::<Vec<_>>(),
        ),
    };
    let on = &solutions[grid];
    let (width, height) = (on.width as usize, on.height as usize);

    let mut inputs = Vec::with_capacity(parts.len());
    let mut headers = Vec::new();
    let mut frames = FrameCounts::default();
    for (index, (part, solved)) in parts.iter().zip(&solutions).enumerate() {
        if stop.requested() {
            return Ok(None);
        }
        progress(format!(
            "placing the stack of {} on the pixels of {}",
            part.label, parts[grid].label
        ));
        let frame = crate::image_io::open_linear_frame(&part.path)
            .map_err(|error| format!("Reading the stack of {}: {error}", part.label))?;
        if index == 0 {
            let needed = (width as u64).saturating_mul(height as u64).saturating_mul(
                BYTES_PER_PART_SAMPLE * parts.len() as u64 * frame.image.channels as u64
                    + BYTES_PER_PIXEL,
            );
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
        let input = pool
            .install(|| {
                FusionInput::prepare(
                    &frame.image,
                    &solved.wcs,
                    &on.wcs,
                    width,
                    height,
                    &FusionPrepareOptions::default(),
                )
            })
            .map_err(|error| could_not_fuse(parts, &error))?;
        if index == grid {
            headers = frame.headers;
        }
        inputs.push(input);
    }
    if stop.requested() {
        return Ok(None);
    }
    progress(format!("fusing the stacks of {} telescopes", parts.len()));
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
    if stop.requested() {
        return Ok(None);
    }

    let scale = on.wcs.scale_arcsec_per_px();
    let mean = |values: &[f64]| values.iter().sum::<f64>() / values.len().max(1) as f64;
    let weights: Vec<f64> = fusion
        .report
        .inputs
        .iter()
        .map(|input| mean(&input.weight))
        .collect();
    let total: f64 = weights.iter().sum();
    let fused_parts: Vec<FusedPart> = parts
        .iter()
        .zip(&fusion.report.inputs)
        .zip(&solutions)
        .zip(&weights)
        .map(|(((part, input), solved), weight)| FusedPart {
            label: part.label.clone(),
            share: if total > 0.0 { weight / total } else { 0.0 },
            star_width_arcsec: mean(&input.fwhm) * scale,
            scale_arcsec: solved.wcs.scale_arcsec_per_px(),
            missing: input.filled,
        })
        .collect();
    let notes = fusion
        .report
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
        .collect();

    let mut cards = vec![seiza_fits::WriteHeaderCard::new(
        "FUSEDN",
        seiza_fits::HeaderValue::Integer(parts.len() as i64),
    )
    .with_comment("stacks of different telescopes fused")];
    cards.extend(frames.cards(parts.len()));
    let temporary = output.with_extension("fusing.fits");
    seiza_stacking::write_processed_image_fits_f32(&temporary, &fusion.image, &headers, &cards)
        .map_err(|error| format!("Writing the fused stack: {error}"))?;
    std::fs::rename(&temporary, output)
        .map_err(|error| format!("Writing {}: {error}", output.display()))?;
    Ok(Some(Fused {
        grid,
        stars: fusion.report.stars,
        parts: fused_parts,
        notes,
    }))
}

/// The place of the smallest of `scales`, the first of equals.
fn finest(scales: &[f64]) -> usize {
    scales
        .iter()
        .enumerate()
        .min_by(|left, right| left.1.total_cmp(right.1))
        .map_or(0, |(index, _)| index)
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
    fn the_grid_is_the_part_with_the_finest_pixels() {
        assert_eq!(finest(&[2.0, 0.8, 1.4]), 1);
        assert_eq!(finest(&[1.0, 1.0]), 0);
    }

    #[test]
    fn a_fusion_is_summed_up_in_one_sentence() {
        let part = |label: &str, share: f64| FusedPart {
            label: label.to_string(),
            share,
            star_width_arcsec: 2.5,
            scale_arcsec: 1.0,
            missing: 0.0,
        };
        let fused = Fused {
            grid: 1,
            stars: 120,
            parts: vec![part("Refractor", 0.38), part("Reflector", 0.62)],
            notes: Vec::new(),
        };
        assert_eq!(
            fused.sentence(),
            "Fused from 2 stacks, weighted by sharpness and noise: Refractor 38%, Reflector 62%. \
             It is on the pixels of Reflector."
        );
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
                path,
                label: label.to_string(),
                hint: PointingHint::default(),
                solution: Some(solution),
            }
        };
        // A long telescope with fine pixels and a noisy stack, and a short
        // one with coarse pixels, broader stars and a deep stack.
        let parts = [
            part("Reflector", 320, 1.0, 3.0, 6.0, 11),
            part("Refractor", 200, 1.6, 4.0, 1.5, 12),
        ];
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
            (fused.parts[0].star_width_arcsec - 3.0).abs() < 0.5,
            "{fused:?}"
        );
        assert!(
            (fused.parts[1].star_width_arcsec - 4.0).abs() < 0.6,
            "{fused:?}"
        );
        assert!((fused.parts[1].scale_arcsec - 1.6).abs() < 1e-6);
        assert!(
            said.iter()
                .any(|doing| doing == "fusing the stacks of 2 telescopes"),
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

    #[test]
    fn stacks_with_no_common_field_are_fused_through_one_that_links_them() {
        let folder = tempfile::tempdir().unwrap();
        // Three fields 320 pixels wide in a row: the outer two do not meet.
        let parts = [("Middle", 200.0), ("West", 0.0), ("East", 400.0)].map(|(label, east)| {
            let path = folder.path().join(format!("{label}.fits"));
            let seed = 20 + east as u64;
            let solution = stack_of(&path, east, 320, 1.0, 3.0, 1.5, seed);
            StackPart {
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

    #[test]
    fn a_failed_fusion_says_which_telescope_s_stack_it_concerns() {
        let part = |label: &str| StackPart {
            path: PathBuf::from(format!("{label}.fits")),
            label: label.to_string(),
            hint: PointingHint::default(),
            solution: None,
        };
        let parts = [part("Refractor"), part("Reflector")];
        let said = could_not_fuse(&parts, &FusionError::PsfStars { input: 1, stars: 3 });
        assert!(said.contains("the stack of Reflector has only 3"), "{said}");
        assert!(fuse_stacks(
            &parts[..1],
            Path::new("fused.fits"),
            &FuseOptions::default(),
            &Stop::new(),
            &mut |_| {}
        )
        .is_err());
    }
}
