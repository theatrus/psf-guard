//! A channel whose lights are from several telescopes: which lights each
//! telescope's stack is made of, the canvas a target's fused stacks share,
//! and what the channel's card records of the stacks it was fused from.

use super::*;
use crate::catalog::StackCatalog;
use psf_guard_quality::astrometry::AstrometryContext;
use psf_stacking::calibration::AppliedCalibration;
use psf_stacking::frame_headers::FrameMeta;
use psf_stacking::fuse::{Cover, Fused, SharedCanvas, StackPart};
use psf_stacking::ids::ImageId;
use psf_stacking::stacking::{PreparedFusion, PreparedTelescope};
use psf_stacking::telescopes::{self, instruments, mosaic_pieces, Overlap, Piece, Telescopes};
use psf_studio_core::calibration::{GaiaSource, StackSolution};
use std::collections::BTreeMap;

/// The catalogs a build is prepared with.
#[derive(Clone, Copy, Default)]
pub(super) struct Catalogs<'a> {
    /// Tells which targets are comets, when the server has it.
    pub comets: Option<&'a seiza::minor_bodies::MinorBodyCatalog>,
    /// Whether the star catalog is installed. Without it, stacks cannot be
    /// plate solved, so they cannot be fused.
    pub stars: bool,
}

/// The folder of the star catalog as plate solving takes it: `None` for
/// Seiza's standard places.
pub fn star_folder(astrometry: &AstrometryContext) -> Option<PathBuf> {
    match astrometry.catalog_source() {
        GaiaSource::Standard => None,
        GaiaSource::At(folder) => Some(folder),
    }
}

/// Whether stacks can be plate solved with the catalogs installed now.
pub fn stars_installed(astrometry: &AstrometryContext) -> bool {
    psf_stacking::fuse::star_catalog_installed(star_folder(astrometry).as_deref())
}

/// The stacks a channel's card was fused from, one for each telescope.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
pub struct StackFusion {
    pub telescopes: Vec<FusedTelescope>,
    /// The telescope whose lights are being stacked, by its place in
    /// `telescopes`, while the build runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stacking: Option<usize>,
    /// One sentence: what each stack counts for, and which pixels the fused
    /// stack is on. Empty until the stacks are fused.
    #[serde(default)]
    pub summary: String,
    /// Sentences a person should read about the result.
    #[serde(default)]
    pub notes: Vec<String>,
}

/// One telescope's stack in a [`StackFusion`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
pub struct FusedTelescope {
    /// The telescope or camera, and for a mosaic whose panels this
    /// telescope shows in places that do not touch, which of the panels.
    pub label: String,
    /// The lights its stack is made from.
    pub image_ids: Vec<ImageId>,
    pub accepted_frames: usize,
    pub rejected_frames: usize,
    pub total_exposure_seconds: f64,
    /// How much of the fused stack is this telescope's, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub share: Option<f64>,
    /// How wide its stars are, in arcseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub star_width_arcsec: Option<f64>,
    /// Its stack's pixel scale, in arcseconds per pixel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scale_arcsec: Option<f64>,
    /// The part of the fused stack it does not cover, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub missing: Option<f64>,
    /// The frame its lights were registered on. Absent for a mosaic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_image_id: Option<ImageId>,
    /// Where the fused stack has that frame's pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sky_orientation: Option<StackSkyOrientation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub calibration: Option<AppliedCalibration>,
    /// Its own stack, before the fusion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub fits_url: Option<String>,
}

impl StackFusion {
    /// The record of a channel that is about to be stacked by telescope.
    pub(super) fn planned(fusion: &PreparedFusion) -> Self {
        Self {
            telescopes: fusion
                .telescopes
                .iter()
                .map(|telescope| FusedTelescope {
                    label: telescope.label.clone(),
                    image_ids: telescope.image_ids.iter().copied().map(ImageId).collect(),
                    ..FusedTelescope::default()
                })
                .collect(),
            ..Self::default()
        }
    }

    /// Records how the stacks were fused.
    pub(super) fn fused(&mut self, fused: &Fused) {
        self.stacking = None;
        self.summary = fused.sentence();
        self.notes = fused.notes.clone();
        for (telescope, part) in self.telescopes.iter_mut().zip(&fused.parts) {
            telescope.share = Some(part.share);
            telescope.star_width_arcsec = part.star_width_arcsec;
            telescope.scale_arcsec = Some(part.scale_arcsec);
            telescope.missing = Some(part.missing);
        }
    }

    /// The telescope whose lights are being stacked.
    pub(super) fn being_stacked(&self) -> Option<&FusedTelescope> {
        self.telescopes.get(self.stacking?)
    }

    /// How many lights the telescopes before the one at `at` have.
    pub(super) fn lights_before(&self, at: usize) -> usize {
        self.telescopes
            .iter()
            .take(at)
            .map(|telescope| telescope.image_ids.len())
            .sum()
    }

    /// The telescope that took a light.
    pub fn telescope_of(&self, image_id: ImageId) -> Option<&FusedTelescope> {
        self.telescopes
            .iter()
            .find(|telescope| telescope.image_ids.contains(&image_id))
    }
}

impl StackGroupStatus {
    /// How the stack was laid out from the reference frame that a light was
    /// registered on: its telescope's, for a fused stack.
    pub(super) fn orientation_for(&self, image_id: ImageId) -> Option<&StackSkyOrientation> {
        match &self.fusion {
            Some(fusion) => fusion.telescope_of(image_id)?.sky_orientation.as_ref(),
            None => self.sky_orientation.as_ref(),
        }
    }

    /// The stacks the channel's frames were integrated into, each with the
    /// frames, calibration and layout it was made with: one for each
    /// telescope of a fused stack, with the telescope's label, or the
    /// channel's one stack.
    pub(super) fn integrated_stacks(&self) -> Vec<(Option<String>, Self)> {
        let Some(fusion) = &self.fusion else {
            return vec![(None, self.clone())];
        };
        fusion
            .telescopes
            .iter()
            .map(|telescope| {
                let stack = Self {
                    frames: self
                        .frames
                        .iter()
                        .filter(|frame| telescope.image_ids.contains(&ImageId(frame.image_id)))
                        .cloned()
                        .collect(),
                    reference_image_id: telescope.reference_image_id,
                    sky_orientation: telescope.sky_orientation.clone(),
                    calibration: telescope.calibration.clone().unwrap_or_default(),
                    fusion: None,
                    ..self.clone()
                };
                (Some(telescope.label.clone()), stack)
            })
            .collect()
    }
}

/// Sorts a channel's `frames` by the telescope and camera in their
/// `headers`, by image. A mosaic's `panels` are its targets and their
/// names; a telescope's lights of panels that do not touch are stacked
/// apart. A light that would be a stack of its own joins the telescope with
/// the most lights, or in a mosaic one that shows its panel. Empty when the
/// lights are one telescope's or cannot be told apart.
pub(super) fn by_telescope(
    ctx: &dyn StackCatalog,
    frames: &[PreparedFrame],
    headers: &HashMap<i32, FrameMeta>,
    panels: Option<&[(i32, String)]>,
) -> Vec<PreparedTelescope> {
    let Some(lights) = frames
        .iter()
        .map(|frame| headers.get(&frame.image_id))
        .collect::<Option<Vec<&FrameMeta>>>()
    else {
        return Vec::new();
    };
    let found = instruments(&lights);
    if found.len() < 2 {
        return Vec::new();
    }
    let by_path: HashMap<&FsPath, &PreparedFrame> = frames
        .iter()
        .map(|frame| (frame.path.as_path(), frame))
        .collect();
    let panel_of = |light: &FrameMeta| {
        by_path
            .get(light.path.as_path())
            .map(|frame| frame.target_id)
    };
    let mut pieces: Vec<Piece<'_>> = Vec::new();
    for telescope in found {
        let Some(panels) = panels else {
            pieces.push(Piece {
                label: telescope.label,
                file_part: telescope.file_part,
                lights: telescope.lights,
                panels: Vec::new(),
            });
            continue;
        };
        let mut shown: BTreeMap<i32, Vec<&FrameMeta>> = BTreeMap::new();
        for light in &telescope.lights {
            if let Some(panel) = panel_of(light) {
                shown.entry(panel).or_default().push(light);
            }
        }
        let named: Vec<(i32, String)> = shown
            .keys()
            .map(|panel| {
                let name = panels.iter().find(|(number, _)| number == panel);
                (
                    *panel,
                    name.map_or_else(|| panel.to_string(), |(_, name)| name.clone()),
                )
            })
            .collect();
        pieces.extend(mosaic_pieces(telescope, &named, panel_of, |left, right| {
            match telescopes::panel_field(&shown[&left])
                .overlaps(&telescopes::panel_field(&shown[&right]))
            {
                Overlap::Yes => true,
                Overlap::No => false,
                // Panels whose lights are not plate solved count as apart:
                // each is stacked on its own, and the fusion joins them.
                Overlap::DependsOnAngle => {
                    let frame = |panel: i32| {
                        shown[&panel].iter().find_map(|light| {
                            frame_on_the_sky(ctx, by_path[light.path.as_path()], light)
                        })
                    };
                    frame(left).zip(frame(right)).is_some_and(|(left, right)| {
                        left.shares(&right) >= telescopes::JOINED_SHARE
                    })
                }
            }
        }));
    }
    let (mut stacked, alone): (Vec<_>, Vec<_>) = pieces
        .into_iter()
        .partition(|piece| piece.lights.len() >= 2);
    let shows = |piece: &Piece<'_>, panel: Option<i32>| {
        panels.is_none() || piece.lights.iter().any(|light| panel_of(light) == panel)
    };
    for piece in alone {
        for light in piece.lights {
            let panel = panel_of(light);
            match stacked.iter_mut().find(|other| shows(other, panel)) {
                Some(other) => other.lights.push(light),
                None => return Vec::new(),
            }
        }
    }
    if stacked.len() < 2 {
        return Vec::new();
    }
    stacked
        .into_iter()
        .map(|piece| {
            let mut panels: Vec<i32> = if panels.is_some() {
                piece
                    .lights
                    .iter()
                    .filter_map(|light| panel_of(light))
                    .collect()
            } else {
                Vec::new()
            };
            panels.sort_unstable();
            panels.dedup();
            PreparedTelescope {
                label: piece.label,
                file_part: piece.file_part,
                image_ids: piece
                    .lights
                    .iter()
                    .map(|light| by_path[light.path.as_path()].image_id)
                    .collect(),
                lights: piece.lights.into_iter().cloned().collect(),
                panels,
            }
        })
        .collect()
}

/// Where a light's frame is, when its plate solution is at hand.
fn frame_on_the_sky(
    ctx: &dyn StackCatalog,
    frame: &PreparedFrame,
    light: &FrameMeta,
) -> Option<psf_stacking::fuse::Canvas> {
    let headers = seiza_image_io::read_header(&frame.path)
        .map(|header| header.cards)
        .unwrap_or_default();
    let (wcs, _) = mono_build::cached_or_embedded_wcs(ctx, frame, &headers)?;
    Some(psf_stacking::fuse::Canvas::of(&StackSolution {
        wcs,
        width: u32::try_from(light.width?).ok()?,
        height: u32::try_from(light.height?).ok()?,
    }))
}

/// How a channel's lights are stacked, as far as its telescopes go.
#[derive(Default)]
pub(super) struct Planned {
    /// How the telescopes' stacks are fused. `None` stacks all of the
    /// lights together.
    pub fusion: Option<PreparedFusion>,
    /// Why they are not fused, when the setting asks for it.
    pub note: Option<String>,
}

/// What the server's setting makes of a channel's `telescopes`, which are
/// none when the lights are one telescope's. `stars` is whether the star
/// catalog is installed.
pub(super) fn plan_fusion(
    telescopes: Vec<PreparedTelescope>,
    mosaic: bool,
    stars: bool,
) -> Planned {
    let choice = telescopes::current();
    if telescopes.is_empty() || choice.telescopes == Telescopes::Together {
        return Planned::default();
    }
    if !stars {
        return Planned {
            fusion: None,
            note: Some(format!(
                "The lights of {} telescopes were stacked together: fusing a stack of each needs \
                 the star catalog, which is not installed",
                telescopes.len()
            )),
        };
    }
    Planned {
        fusion: Some(PreparedFusion {
            telescopes,
            cover: if mosaic { Cover::AllSky } else { choice.cover },
        }),
        note: None,
    }
}

/// The place of the frame with the best grade among `frames`, the earliest
/// of several.
pub(super) fn best_graded(frames: &[PreparedFrame]) -> Option<usize> {
    (0..frames.len()).min_by(|left, right| {
        let (left, right) = (&frames[*left], &frames[*right]);
        right
            .quality_score
            .unwrap_or(0.0)
            .total_cmp(&left.quality_score.unwrap_or(0.0))
            .then_with(|| left.acquired_date.cmp(&right.acquired_date))
            .then_with(|| left.image_id.cmp(&right.image_id))
    })
}

/// Adds how a channel is fused to its identity, so that another set of
/// telescopes, another choice of sky or another way to fuse makes another
/// stack. A channel that is not fused adds nothing and keeps its identity.
pub(super) fn hash_fusion(digest: &mut Sha256, fusion: &PreparedFusion) {
    digest.update(b"\0telescopes\0");
    digest.update(psf_stacking::fuse::made_with().as_bytes());
    digest.update(format!("{:?}", fusion.cover).as_bytes());
    for telescope in &fusion.telescopes {
        digest.update(b"\0");
        digest.update(telescope.file_part.as_bytes());
        for image_id in &telescope.image_ids {
            digest.update(image_id.to_le_bytes());
        }
        let overscan = telescope
            .lights
            .first()
            .and_then(|light| psf_stacking::calibration::overscan::geometry_for_path(&light.path));
        digest.update(psf_stacking::calibration::overscan::cache_key(
            overscan.as_ref(),
        ));
    }
}

/// One telescope's stack in a build's folder.
pub(super) fn telescope_fits_path(
    stack_root: &FsPath,
    job_id: &str,
    group_index: usize,
    telescope: usize,
) -> PathBuf {
    stack_dir(stack_root, job_id).join(format!("group-{group_index}-telescope-{telescope}.fits"))
}

/// The canvas a target's fused stacks are placed on, so that its filters
/// share one grid. It is kept beside the stacks.
pub struct KeptCanvas {
    path: PathBuf,
    cover: Cover,
}

impl KeptCanvas {
    /// The canvas kept in the file at `path`, for stacks that `cover` this
    /// much of the sky.
    pub fn at(path: PathBuf, cover: Cover) -> Self {
        Self { path, cover }
    }

    pub(super) fn of(
        stack_root: &FsPath,
        target: StackTarget,
        cover: Cover,
        north_up: bool,
    ) -> Self {
        let cover_name = match cover {
            Cover::OneFrame => "frame",
            Cover::AllSky => "sky",
        };
        let turned = if north_up { "north-up" } else { "as-taken" };
        Self {
            path: psf_stacking::hosted::stack_canvases(stack_root)
                .join(format!("{}-{cover_name}-{turned}.json", target.get())),
            cover,
        }
    }

    /// The canvas kept now. `None` before the target's first fused stack.
    pub fn kept(&self) -> Option<SharedCanvas> {
        let text = std::fs::read(&self.path).ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// The canvas for `stacks`, which are plate solved: the target's, while
    /// it suits them, or a new one, which the target then has. At most
    /// `at_once` of them are fused into one stack, which a new canvas must
    /// leave the memory for.
    pub fn for_stacks(
        &self,
        stacks: &[&StackPart],
        at_once: usize,
    ) -> Result<SharedCanvas, String> {
        // The scale and the sky these stacks call for, whatever memory is
        // free now.
        let wanted = SharedCanvas::lay_out(stacks, self.cover, None, None)?;
        if let Some(canvas) = self.kept().filter(|kept| suits(kept, &wanted, stacks)) {
            return Ok(canvas);
        }
        // A one-shot-color stack has three channels, and nothing here says
        // which these are.
        let most = psf_stacking::fuse::largest_canvas(at_once, 3);
        SharedCanvas::lay_out(stacks, self.cover, None, most)
    }

    /// Keeps `canvas` for the target's other filters.
    pub fn keep(&self, canvas: &SharedCanvas) -> Result<(), String> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|error| format!("Creating {}: {error}", folder.display()))?;
        }
        super::stretch::write_json_atomic(&self.path, canvas)
    }
}

/// A telescope's stack laid out as `own` says, placed on the fused stack's
/// canvas by `placing`: where the canvas has its reference frame's pixels.
pub(super) fn placed(
    own: StackSkyOrientation,
    placing: seiza_stacking::AffineTransform,
    canvas: &psf_stacking::fuse::Canvas,
) -> StackSkyOrientation {
    StackSkyOrientation {
        output_width: canvas.width as usize,
        output_height: canvas.height as usize,
        source_to_output: own.source_to_output.then(placing),
        ..own
    }
}

/// Whether `stacks`, which call for a canvas like `wanted`, lose neither
/// detail nor sky on `canvas`.
fn suits(canvas: &SharedCanvas, wanted: &SharedCanvas, stacks: &[&StackPart]) -> bool {
    const COARSER: f64 = 1.05;
    let mut shown = stacks
        .iter()
        .filter_map(|stack| stack.solution.as_ref())
        .map(|solution| canvas.canvas.shows(solution));
    canvas.cover == wanted.cover
        && canvas.telescope_scale_arcsec <= COARSER * wanted.telescope_scale_arcsec
        && match canvas.cover {
            // A telescope may point elsewhere for one filter, but the
            // picture stays where most of a stack is.
            Cover::OneFrame => {
                let shown: Vec<f64> = shown.collect();
                shown.iter().all(|shown| *shown > 0.0) && shown.iter().any(|shown| *shown > 0.5)
            }
            Cover::AllSky => shown.all(|shown| shown >= 0.98),
        }
}

#[cfg(test)]
mod tests;
