//! Stacks on the sky: the plate solution of a stack's output grid, carried
//! from its frames' solutions through registration, cropping and any turn,
//! for the image viewers and the sky map.

use psf_guard_quality::astrometry::AstrometrySolutionResponse;
use psf_stacking::ids::{ImageId, StackTarget};
use psf_stacking::stacking::StackSkyOrientation;
use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::{catalog::StackCatalog, LatestStackPreviewGroup};
use psf_guard_core::sky_preview::{SkyPreview, SkyTanWcs};

type Ranked<R> = HashMap<StackTarget, Vec<(R, SkyPreview)>>;

/// Every finished stack of each target that can be drawn: one per colour
/// composition and one per filter, best first. A current colour stack
/// comes before an outdated one, the newest first; then mono stacks, the
/// most integration first.
pub fn stacks_for(context: &dyn StackCatalog) -> HashMap<StackTarget, Vec<SkyPreview>> {
    use super::{
        color::{LatestStackColorPreviews, StackColorKind},
        LatestStackPreviews, StackGroupState, StackJobState,
    };
    let mut solutions = Solutions::of(context);

    use psf_stacking::hosted::{stack_folder, stack_kind, stacks};
    let stacks = stacks(&context.catalog().stack_root);
    let mono: Vec<LatestStackPreviewGroup> =
        super::read_latest_indices::<LatestStackPreviews>(&stacks)
            .into_iter()
            .flat_map(|index| index.groups)
            .collect();

    // Per target and composition, the best colour stack and its rank.
    let mut colour: HashMap<(StackTarget, String), ((bool, i64), SkyPreview)> = HashMap::new();
    for index in super::read_latest_indices::<LatestStackColorPreviews>(&stack_folder(
        &context.catalog().stack_root,
        stack_kind::COLOR,
    )) {
        for job in index.jobs {
            if job.state != StackJobState::Completed || job.preview_url.is_empty() {
                continue;
            }
            // A current stack beats an outdated one; among equals, the newest.
            let rank = (!job.outdated, job.created_unix_seconds);
            let label = match job.kind {
                StackColorKind::Rgb => "RGB",
                StackColorKind::Lrgb => "LRGB",
                StackColorKind::Narrowband => {
                    job.palette.map_or("Narrowband", |palette| palette.label())
                }
            };
            let slot = (job.target_id, label.to_string());
            if colour.get(&slot).is_some_and(|(best, _)| *best >= rank) {
                continue;
            }
            let (width, height, wcs) = colour_grid(&job, &mono, &mut solutions);
            colour.insert(
                slot,
                (
                    rank,
                    SkyPreview {
                        url: job.preview_url.clone(),
                        width,
                        height,
                        kind: "color",
                        filter: None,
                        key: format!("color:{label}"),
                        label: label.to_string(),
                        wcs,
                    },
                ),
            );
        }
    }

    // Per target and filter, the ready mono stack with the most integration.
    let mut mono_best: HashMap<(StackTarget, String), (f64, SkyPreview)> = HashMap::new();
    for latest in &mono {
        let group = &latest.group;
        let Some(url) = group.preview_url.clone() else {
            continue;
        };
        if group.state != StackGroupState::Ready {
            continue;
        }
        let slot = (group.target_id, group.filter_name.clone());
        if mono_best
            .get(&slot)
            .is_some_and(|(best, _)| *best >= group.total_exposure_seconds)
        {
            continue;
        }
        let (width, height, wcs) = mono_grid(&latest.job_id, group, &mut solutions);
        mono_best.insert(
            slot,
            (
                group.total_exposure_seconds,
                SkyPreview {
                    url,
                    width,
                    height,
                    kind: "mono",
                    filter: Some(group.filter_name.clone()),
                    key: format!("mono:{}", group.filter_name),
                    label: group.filter_name.clone(),
                    wcs,
                },
            ),
        );
    }

    let mut ranked_colour: Ranked<(bool, i64)> = HashMap::new();
    for ((target, _), entry) in colour {
        ranked_colour.entry(target).or_default().push(entry);
    }
    let mut ranked_mono: Ranked<f64> = HashMap::new();
    for ((target, _), entry) in mono_best {
        ranked_mono.entry(target).or_default().push(entry);
    }
    let targets: HashSet<StackTarget> = ranked_colour
        .keys()
        .chain(ranked_mono.keys())
        .copied()
        .collect();
    targets
        .into_iter()
        .map(|target| {
            let mut colour = ranked_colour.remove(&target).unwrap_or_default();
            colour.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.key.cmp(&b.1.key)));
            let mut mono = ranked_mono.remove(&target).unwrap_or_default();
            mono.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.key.cmp(&b.1.key)));
            let stacks = colour
                .into_iter()
                .map(|(_, preview)| preview)
                .chain(mono.into_iter().map(|(_, preview)| preview))
                .collect();
            (target, stacks)
        })
        .collect()
}

/// The plate solutions a stack's grid is found from: its frames', read once
/// per frame, and those of the canvases stacks of several telescopes are
/// fused on.
struct Solutions<'a> {
    context: &'a dyn StackCatalog,
    frames: HashMap<ImageId, Option<AstrometrySolutionResponse>>,
}

impl<'a> Solutions<'a> {
    fn of(context: &'a dyn StackCatalog) -> Self {
        Self {
            context,
            frames: HashMap::new(),
        }
    }

    /// The solution kept of a frame's own pixels.
    fn of_frame(&mut self, image_id: ImageId) -> Option<AstrometrySolutionResponse> {
        self.frames
            .entry(image_id)
            .or_insert_with(|| {
                psf_guard_quality::astrometry::persisted_pixel_analysis(
                    self.context.catalog().cache_dir_path.as_path(),
                    image_id,
                )
                .and_then(|analysis| analysis.solution)
            })
            .clone()
    }

    /// The solution of the canvas a stack was fused on, which its FITS file
    /// has: no frame has that grid. `None` for any other stack.
    fn of_canvas(
        &self,
        job_id: &str,
        group_index: usize,
        orientation: Option<&StackSkyOrientation>,
    ) -> Option<AstrometrySolutionResponse> {
        let orientation = orientation.filter(|orientation| orientation.is_current())?;
        if !super::canvas_astrometry::is_mosaic(Some(orientation)) {
            return None;
        }
        let path = super::fits_path(
            self.context.catalog().stack_root.as_path(),
            job_id,
            group_index,
        );
        let wcs = psf_studio_core::shared_canvas::canvas_solution(&path)?;
        let (width, height) = (orientation.output_width, orientation.output_height);
        let (center_ra_deg, center_dec_deg) =
            wcs.pixel_to_world((width as f64 - 1.0) / 2.0, (height as f64 - 1.0) / 2.0);
        Some(AstrometrySolutionResponse {
            center_ra_deg,
            center_dec_deg,
            pixel_scale_arcsec_per_pixel: wcs.scale_arcsec_per_px(),
            matched_stars: 0,
            rms_arcsec: 0.0,
            image_width: u32::try_from(width).ok()?,
            image_height: u32::try_from(height).ok()?,
            wcs: psf_guard_quality::astrometry::WcsResponse {
                crval: [wcs.crval.0, wcs.crval.1],
                crpix: [wcs.crpix.0, wcs.crpix.1],
                cd: wcs.cd,
                ctype: ["RA---TAN".into(), "DEC--TAN".into()],
                cunit: ["deg".into(), "deg".into()],
                radesys: "ICRS".into(),
                equinox: 2000.0,
            },
            footprint: Vec::new(),
            objects: Vec::new(),
            catalog_version: None,
            capture_time: None,
        })
    }
}

/// A plate solution of a stack's output grid, in the shape the image viewers
/// draw a frame's solution: its size, centre, scale and a TAN WCS whose
/// CRPIX counts from 0.
#[derive(Debug, Clone, Serialize)]
pub struct StackSolution {
    pub image_width: usize,
    pub image_height: usize,
    pub center_ra_deg: f64,
    pub center_dec_deg: f64,
    pub pixel_scale_arcsec_per_pixel: f64,
    pub wcs: psf_guard_quality::astrometry::WcsResponse,
}

impl StackSolution {
    fn on_grid(width: usize, height: usize, wcs: SkyTanWcs) -> Option<Self> {
        if width <= 1 || height <= 1 {
            return None;
        }
        let response = psf_guard_quality::astrometry::WcsResponse {
            crval: [wcs.crval1, wcs.crval2],
            crpix: [wcs.crpix1, wcs.crpix2],
            cd: [[wcs.cd11, wcs.cd12], [wcs.cd21, wcs.cd22]],
            ctype: ["RA---TAN".into(), "DEC--TAN".into()],
            cunit: ["deg".into(), "deg".into()],
            radesys: "ICRS".into(),
            equinox: 2000.0,
        };
        let projection = psf_guard_quality::astrometry::wcs_from_response(&response);
        let (center_ra_deg, center_dec_deg) =
            projection.pixel_to_world((width as f64 - 1.0) / 2.0, (height as f64 - 1.0) / 2.0);
        Some(Self {
            image_width: width,
            image_height: height,
            center_ra_deg,
            center_dec_deg,
            pixel_scale_arcsec_per_pixel: projection.scale_arcsec_per_px(),
            wcs: response,
        })
    }
}

/// The plate solution of a mono stack's output grid, from its reference
/// frame's solution or any integrated frame's, or from the canvas it was
/// fused on.
pub(crate) fn mono_stack_solution(
    context: &dyn StackCatalog,
    job_id: &str,
    group: &super::StackGroupStatus,
) -> Option<StackSolution> {
    let (width, height, wcs) = mono_grid(job_id, group, &mut Solutions::of(context));
    StackSolution::on_grid(width, height, wcs?)
}

/// The plate solution of a colour stack's output grid, through any channel
/// with a solved frame, as cropped.
pub(crate) fn colour_stack_solution(
    context: &dyn StackCatalog,
    job: &super::color::StackColorJob,
) -> Option<StackSolution> {
    use super::LatestStackPreviews;
    use psf_stacking::hosted::stacks;
    let mono: Vec<_> = super::read_latest_indices::<LatestStackPreviews>(&stacks(
        context.catalog().stack_root.as_path(),
    ))
    .into_iter()
    .flat_map(|index| index.groups)
    .collect();
    let (width, height, wcs) = colour_grid(job, &mono, &mut Solutions::of(context));
    StackSolution::on_grid(width, height, wcs?)
}

/// The frame a colour stack's reference channel was registered on.
pub(crate) fn colour_reference_image(
    context: &dyn StackCatalog,
    job: &super::color::StackColorJob,
) -> Option<ImageId> {
    use super::LatestStackPreviews;
    use psf_stacking::hosted::stacks;
    let source = colour_reference_source(job)?;
    super::read_latest_indices::<LatestStackPreviews>(&stacks(
        context.catalog().stack_root.as_path(),
    ))
    .into_iter()
    .flat_map(|index| index.groups.into_iter().map(|latest| latest.group))
    .find(|group| group.target_id == job.target_id && group.filter_name == source.filter_name)?
    .reference_image_id
}

/// The channel a colour stack's grid is: red for RGB, luminance for LRGB, H-alpha
/// for narrowband, or the first channel when that one is missing.
fn colour_reference_source(
    job: &super::color::StackColorJob,
) -> Option<&super::color::StackColorSource> {
    use super::color::{StackColorKind, StackColorRole};
    let reference_role = match job.kind {
        StackColorKind::Rgb => StackColorRole::Red,
        StackColorKind::Lrgb => StackColorRole::Luminance,
        StackColorKind::Narrowband => StackColorRole::Ha,
    };
    job.sources
        .iter()
        .find(|source| source.role == reference_role)
        .or_else(|| job.sources.first())
}

/// The output grid of a mono stack and, when a solution reaches it, a TAN
/// solution on that grid.
fn mono_grid(
    job_id: &str,
    group: &super::StackGroupStatus,
    solutions: &mut Solutions,
) -> (usize, usize, Option<SkyTanWcs>) {
    let solution = grid_solution(job_id, group, solutions);
    preview_geometry(group.sky_orientation.as_ref(), solution.as_ref())
}

/// The output grid of a colour stack and, when a solution reaches it, a TAN
/// solution on that grid, as cropped. Any channel with a solved frame
/// reaches it; see the steps below.
fn colour_grid(
    job: &super::color::StackColorJob,
    mono: &[LatestStackPreviewGroup],
    solutions: &mut Solutions,
) -> (usize, usize, Option<SkyTanWcs>) {
    let reference = colour_reference_source(job);
    let orientation = reference
        .and_then(|source| source.sky_orientation.as_ref())
        .filter(|orientation| orientation.is_current());
    // The colour grid is the reference channel's published grid. Any
    // channel with a solved frame reaches it: frame → that channel's
    // reference frame (its registration) → its published output (its
    // orientation) → the colour grid (the channel registration).
    let solution = reference
        .into_iter()
        .chain(
            job.sources
                .iter()
                .filter(|source| Some(*source) != reference),
        )
        .find_map(|source| {
            let latest = mono.iter().find(|latest| {
                latest.group.target_id == job.target_id
                    && latest.group.filter_name == source.filter_name
            })?;
            let (solution, frame_to_group) =
                grid_solution(&latest.job_id, &latest.group, solutions)?;
            let to_output = source
                .sky_orientation
                .as_ref()
                .filter(|orientation| orientation.is_current())
                .map_or(seiza_stacking::AffineTransform::IDENTITY, |orientation| {
                    orientation.source_to_output
                });
            let to_colour = source
                .registration_transform
                .map_or(seiza_stacking::AffineTransform::IDENTITY, similarity_affine);
            Some((
                solution,
                compose(to_colour, compose(to_output, frame_to_group)),
            ))
        });
    let (grid_width, grid_height) = match (orientation, &solution) {
        (Some(orientation), _) => (orientation.output_width, orientation.output_height),
        (None, Some((solution, _))) => (
            solution.image_width as usize,
            solution.image_height as usize,
        ),
        (None, None) => (1, 1),
    };
    let (_, _, wcs) = preview_geometry(None, solution.as_ref());
    let (width, height, wcs) = match &job.crop_report {
        Some(crop) => (
            crop.width,
            crop.height,
            wcs.map(|wcs| SkyTanWcs {
                crpix1: wcs.crpix1 - crop.x as f64,
                crpix2: wcs.crpix2 - crop.y as f64,
                ..wcs
            }),
        ),
        None => (grid_width, grid_height, wcs),
    };
    (width, height, wcs)
}

/// A plate solution on a stack's reference grid: the reference frame's own
/// when it is solved, else any integrated frame's carried through the
/// registration that placed it on the grid. A fused stack's frames are
/// registered on their own telescope's reference, and are carried from
/// there to the stack and back to the grid. A stack of several telescopes'
/// stacks has no frames on its grid, and its canvas's own solution.
fn grid_solution(
    job_id: &str,
    group: &super::StackGroupStatus,
    solutions: &mut Solutions,
) -> Option<(AstrometrySolutionResponse, seiza_stacking::AffineTransform)> {
    let own = match group.reference_image_id {
        Some(image_id) => solutions.of_frame(image_id),
        None => solutions.of_canvas(job_id, group.index, group.sky_orientation.as_ref()),
    };
    if let Some(solution) = own {
        return Some((solution, seiza_stacking::AffineTransform::IDENTITY));
    }
    group
        .frames
        .iter()
        .filter(|frame| matches!(frame.disposition.as_str(), "accepted" | "reference"))
        .find_map(|frame| {
            let image_id = ImageId::from(frame.image_id);
            let mapping = frame.registered_mapping.as_ref()?;
            let to_reference = similarity_affine(mapping.transform());
            let to_grid = match &group.fusion {
                None => to_reference,
                Some(_) => {
                    let to_stack = group.orientation_for(image_id)?.source_to_output;
                    let back = inverse(group.sky_orientation.as_ref()?.source_to_output)?;
                    compose(back, compose(to_stack, to_reference))
                }
            };
            Some((solutions.of_frame(image_id)?, to_grid))
        })
}

/// A registration's similarity as the affine it is.
fn similarity_affine(
    transform: seiza_stacking::SimilarityTransform,
) -> seiza_stacking::AffineTransform {
    let (sin, cos) = transform.rotation_radians.sin_cos();
    seiza_stacking::AffineTransform {
        matrix: [
            [transform.scale * cos, -transform.scale * sin],
            [transform.scale * sin, transform.scale * cos],
        ],
        translation_x: transform.translation_x,
        translation_y: transform.translation_y,
    }
}

/// The affine that undoes `affine`, when it can be undone.
fn inverse(affine: seiza_stacking::AffineTransform) -> Option<seiza_stacking::AffineTransform> {
    let [[a, b], [c, d]] = affine.matrix;
    let det = a * d - b * c;
    if det.abs() < 1e-12 {
        return None;
    }
    let matrix = [[d / det, -b / det], [-c / det, a / det]];
    let (x, y) = (affine.translation_x, affine.translation_y);
    Some(seiza_stacking::AffineTransform {
        matrix,
        translation_x: -(matrix[0][0] * x + matrix[0][1] * y),
        translation_y: -(matrix[1][0] * x + matrix[1][1] * y),
    })
}

/// `after ∘ before`: apply `before`, then `after`.
fn compose(
    after: seiza_stacking::AffineTransform,
    before: seiza_stacking::AffineTransform,
) -> seiza_stacking::AffineTransform {
    let [[aa, ab], [ac, ad]] = after.matrix;
    let [[ba, bb], [bc, bd]] = before.matrix;
    seiza_stacking::AffineTransform {
        matrix: [
            [aa * ba + ab * bc, aa * bb + ab * bd],
            [ac * ba + ad * bc, ac * bb + ad * bd],
        ],
        translation_x: aa * before.translation_x + ab * before.translation_y + after.translation_x,
        translation_y: ac * before.translation_x + ad * before.translation_y + after.translation_y,
    }
}

/// The output grid of a stack and, when a solution reaches it, a TAN
/// solution on that grid: the solved frame's solution carried through the
/// registration that placed the frame and the affine that laid the stack
/// out.
fn preview_geometry(
    orientation: Option<&psf_stacking::stacking::StackSkyOrientation>,
    solution: Option<&(
        psf_guard_quality::astrometry::AstrometrySolutionResponse,
        seiza_stacking::AffineTransform,
    )>,
) -> (usize, usize, Option<SkyTanWcs>) {
    let orientation = orientation.filter(|orientation| orientation.is_current());
    let (width, height) = match (orientation, solution) {
        (Some(orientation), _) => (orientation.output_width, orientation.output_height),
        (None, Some((solution, _))) => (
            solution.image_width as usize,
            solution.image_height as usize,
        ),
        (None, None) => (1, 1),
    };
    let Some((solution, frame_to_grid)) = solution else {
        return (width, height, None);
    };
    // One affine from the solved frame's pixels to the output grid.
    let total = match orientation {
        Some(orientation) => compose(orientation.source_to_output, *frame_to_grid),
        None => *frame_to_grid,
    };
    let [[a, b], [c, d]] = total.matrix;
    let (tx, ty) = (total.translation_x, total.translation_y);
    let det = a * d - b * c;
    if det.abs() < 1e-12 {
        return (width, height, None);
    }
    let [[cd11, cd12], [cd21, cd22]] = solution.wcs.cd;
    let [crpix1, crpix2] = solution.wcs.crpix;
    let [crval1, crval2] = solution.wcs.crval;
    // frame = M⁻¹(output − t): the intermediate coordinates become
    // CD·M⁻¹·(output − (M·crpix + t)).
    let (ia, ib, ic, id) = (d / det, -b / det, -c / det, a / det);
    let wcs = SkyTanWcs {
        crpix1: a * crpix1 + b * crpix2 + tx,
        crpix2: c * crpix1 + d * crpix2 + ty,
        crval1,
        crval2,
        cd11: cd11 * ia + cd12 * ic,
        cd12: cd11 * ib + cd12 * id,
        cd21: cd21 * ia + cd22 * ic,
        cd22: cd21 * ib + cd22 * id,
    };
    (width, height, Some(wcs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_half_turned_stack_carries_its_solution_through_the_turn() {
        // A 100x50 reference frame solved with north up and 1"/px, published
        // turned half a turn: the output's reference pixel is the frame's
        // mirrored through the centre, and the CD matrix flips sign.
        let solution = psf_guard_quality::astrometry::AstrometrySolutionResponse {
            center_ra_deg: 10.0,
            center_dec_deg: 20.0,
            pixel_scale_arcsec_per_pixel: 1.0,
            matched_stars: 0,
            rms_arcsec: 0.0,
            image_width: 100,
            image_height: 50,
            wcs: psf_guard_quality::astrometry::WcsResponse {
                crval: [10.0, 20.0],
                crpix: [49.5, 24.5],
                cd: [[-1.0 / 3600.0, 0.0], [0.0, 1.0 / 3600.0]],
                ctype: ["RA---TAN".into(), "DEC--TAN".into()],
                cunit: ["deg".into(), "deg".into()],
                radesys: "ICRS".into(),
                equinox: 2000.0,
            },
            footprint: Vec::new(),
            objects: Vec::new(),
            catalog_version: None,
            capture_time: None,
        };
        let orientation = psf_stacking::stacking::StackSkyOrientation {
            convention: psf_stacking::stacking::SOURCE_ORIENTATION_NAME.into(),
            version: seiza_stacking::SKY_ORIENTATION_VERSION,
            source: "test".into(),
            output_width: 100,
            output_height: 50,
            source_to_output: seiza_stacking::AffineTransform {
                matrix: [[-1.0, 0.0], [0.0, -1.0]],
                translation_x: 99.0,
                translation_y: 49.0,
            },
        };
        let solved = (solution.clone(), seiza_stacking::AffineTransform::IDENTITY);
        let (width, height, wcs) = preview_geometry(Some(&orientation), Some(&solved));
        let wcs = wcs.expect("a composed solution");
        assert_eq!((width, height), (100, 50));
        assert!((wcs.crpix1 - 49.5).abs() < 1e-9 && (wcs.crpix2 - 24.5).abs() < 1e-9);
        assert!(
            (wcs.cd11 - 1.0 / 3600.0).abs() < 1e-12,
            "east flips: {}",
            wcs.cd11
        );
        assert!(
            (wcs.cd22 + 1.0 / 3600.0).abs() < 1e-12,
            "north flips: {}",
            wcs.cd22
        );
        // Without an orientation the frame's own solution is passed through.
        let (_, _, plain) = preview_geometry(None, Some(&solved));
        assert!((plain.unwrap().cd11 + 1.0 / 3600.0).abs() < 1e-12);
        // A frame registered with a quarter turn onto the grid turns the
        // solution with it: both sky axes now run along the other grid axis.
        let quarter = seiza_stacking::AffineTransform {
            matrix: [[0.0, -1.0], [1.0, 0.0]],
            translation_x: 49.0,
            translation_y: 0.0,
        };
        let (_, _, turned) = preview_geometry(None, Some(&(solution, quarter)));
        let turned = turned.unwrap();
        assert!(
            turned.cd11.abs() < 1e-12 && turned.cd22.abs() < 1e-12,
            "{turned:?}"
        );
        assert!(
            (turned.cd12 + 1.0 / 3600.0).abs() < 1e-12
                && (turned.cd21 + 1.0 / 3600.0).abs() < 1e-12,
            "{turned:?}"
        );
    }

    #[test]
    fn a_stack_solution_reports_its_grid_centre_and_scale() {
        // North up at 2"/px with the reference pixel in the middle of a
        // 101x51 grid: the centre is the reference point.
        let wcs = SkyTanWcs {
            crpix1: 50.0,
            crpix2: 25.0,
            crval1: 83.8,
            crval2: -5.4,
            cd11: -2.0 / 3600.0,
            cd12: 0.0,
            cd21: 0.0,
            cd22: 2.0 / 3600.0,
        };
        let solution = StackSolution::on_grid(101, 51, wcs).expect("a solution on the grid");
        assert_eq!((solution.image_width, solution.image_height), (101, 51));
        assert!((solution.center_ra_deg - 83.8).abs() < 1e-9);
        assert!((solution.center_dec_deg + 5.4).abs() < 1e-9);
        assert!((solution.pixel_scale_arcsec_per_pixel - 2.0).abs() < 1e-6);
        assert_eq!(solution.wcs.crpix, [50.0, 25.0]);
        assert_eq!(solution.wcs.cd, [[-2.0 / 3600.0, 0.0], [0.0, 2.0 / 3600.0]]);
        // The placeholder grid of a stack nothing reached has no solution.
        assert!(StackSolution::on_grid(1, 1, wcs).is_none());
    }
}
