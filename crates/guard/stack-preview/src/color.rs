//! On-demand color previews composed from persisted per-filter stack artifacts.
//!
//! The channel stacks remain the source of truth. Color jobs capture their
//! exact artifact revisions, register them to a common pixel grid, and then
//! delegate RGB/LRGB/narrowband composition to `seiza-stacking`.
//!
//! This file holds the request, job and progress types the module's parts
//! share. `routes` serves the color preview routes. `prepare` checks a
//! request and resolves its processing, `identity` computes the ids its
//! results are cached under, and `queue` puts the composition in the line.
//! `run` runs it as a job: `compose` registers and combines the channels,
//! `tools` runs the channel tools, and `calibrate` calibrates and stretches
//! the result. `sources` lists the channel stacks a target offers,
//! `after_build` plans the previews composed after a build, and `inputs` and
//! `storage` read and write a composition's files.

#[path = "comet_color.rs"]
pub mod comet;
#[path = "emission.rs"]
pub mod emission;
#[path = "narrowband.rs"]
pub mod narrowband;

mod after_build;
mod calibrate;
mod compose;
mod identity;
mod inputs;
mod prepare;
mod progress;
mod queue;
mod routes;
mod run;
mod sources;
mod storage;
mod tools;

pub(super) use after_build::{
    named_families, requests_after_build, with_newest_sources, SourceFamily,
};
pub(crate) use prepare::one_scale_for_each_line;
#[cfg(test)]
pub(super) use prepare::{channel_card_processing, prepare_color_job};
pub(super) use prepare::{prepare_color_job_with_mosaic_solve, reference_camera};
use psf_stacking::ids::{ImageId, ProjectId, StackTarget};
pub(super) use queue::{enqueue_color_job, preparing_color_job, start_prepared_color};
pub use routes::{
    download_stack_color_fits, get_stack_color_catalog, get_stack_color_continuum_artifact,
    get_stack_color_image, get_stack_color_job, get_stack_color_solution, read_stack_color_window,
    start_stack_color,
};
pub(super) use routes::{load_persisted_color_job, stream_artifact};
pub(super) use sources::{collect_sources, load_latest_stacks, retained_calibration_source};
#[cfg(test)]
pub(super) use sources::{outdated_reason, write_placeholder_artifacts};
#[cfg(test)]
pub(super) use storage::persist_latest_color;
pub(crate) use storage::target_color_picture;
pub(super) use storage::{
    color_fits_path, color_job_artifacts_exist, color_manifest_path, color_original_preview_path,
    latest_color_rc_astro_ids,
};

use super::color_calibration::{
    ColorCalibrationPlan, StackColorCalibration, StackColorCalibrationBasis,
    StackColorCalibrationOutcome,
};
use super::{StackJobState, SEIZA_STACKING_OUTPUT_VERSION};
use axum::response::Response;
use seiza_background::{BackgroundFit, ProtectedRegion};
use seiza_compose::{
    combine_rgb, ColorCrop, ColorNormalization, ColorOptions, CropReport, NarrowbandPalette,
};
use seiza_stacking::{resample_to_reference_with_gpu, write_processed_image_fits_f32, LinearImage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use crate::catalog::RouteStacks;
use psf_guard_api::error::AppError;
// Shared with PSF Studio.
use calibrate::RGB_ROLES;
use inputs::cached_color_inputs;
use psf_stacking::ids::DatabaseId;
pub use psf_studio_core::color::{StackBackgroundExtraction, StackColorRole};

const STACK_COLOR_CACHE_VERSION: u32 = 18;
const COLOR_INPUT_CACHE_VERSION: u32 = 4;
/// Where a build's deconvolution and RC-Astro tools run, and how. 1: on each
/// channel's own stack, before background extraction and registration, in
/// the cache its channel card uses. 2: rc-astro keeps the rows in the order
/// they are stored. Builds with tools from before (0, after registration)
/// and builds with RC-Astro from version 1 are out of date; builds without
/// tools keep their ids.
const COLOR_CHANNEL_TOOLS_VERSION: u32 = 2;
/// The Seiza Background release in this build, which background
/// extraction caches record.
pub const SEIZA_BACKGROUND_VERSION: &str = env!("PSF_GUARD_SEIZA_BACKGROUND_VERSION");

/// How a color preview is trimmed to the sky every channel covers.
///
/// Registering one filter stack onto another leaves blank edges where a source
/// frame did not reach. Previews default to keeping them, which is the shape
/// every earlier release produced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "kebab-case")]
pub enum StackColorCrop {
    /// Keep the whole reference grid, blank edges included.
    #[default]
    None,
    /// Keep the box the covered pixels span.
    Bounds,
    /// Keep the largest rectangle every channel covers in full.
    Inscribed,
}

impl StackColorCrop {
    fn seiza(self) -> ColorCrop {
        match self {
            Self::None => ColorCrop::None,
            Self::Bounds => ColorCrop::Bounds,
            Self::Inscribed => ColorCrop::Inscribed,
        }
    }
}

/// What a crop kept, and which channel is most likely to have bounded it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct StackColorCropReport {
    /// Width of the shared input grid.
    pub grid_width: usize,
    /// Height of the shared input grid.
    pub grid_height: usize,
    /// Horizontal origin of the kept region on that grid.
    pub x: usize,
    /// Vertical origin of the kept region on that grid.
    pub y: usize,
    /// Width of the kept region.
    pub width: usize,
    /// Height of the kept region.
    pub height: usize,
    /// Share of the input grid the kept region covers, from zero to one.
    pub retained_fraction: f64,
    /// One entry per input channel, in the order they were composed.
    pub channels: Vec<StackColorChannelCoverage>,
}

impl StackColorCropReport {
    /// Convert a `seiza-stacking` report, naming each entry with the role that
    /// produced it.
    ///
    /// `roles` lists the channels in the order they were passed to the
    /// composition, which is the order the report preserves.
    fn from_seiza(report: &CropReport, roles: &[StackColorRole]) -> Self {
        Self {
            grid_width: report.grid_width,
            grid_height: report.grid_height,
            x: report.region.x,
            y: report.region.y,
            width: report.region.width,
            height: report.region.height,
            retained_fraction: report.retained_fraction(),
            channels: report
                .channels
                .iter()
                .enumerate()
                .map(|(index, channel)| StackColorChannelCoverage {
                    role: roles.get(index).copied(),
                    name: channel.name.clone(),
                    covered_pixels: channel.covered_pixels,
                    center_offset_pixels: channel.center_offset_pixels(),
                    off_center: channel.off_center,
                })
                .collect(),
        }
    }
}

/// What one channel covered of the shared grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct StackColorChannelCoverage {
    pub role: Option<StackColorRole>,
    /// Channel name as `seiza-stacking` reported it, for example `OIII`.
    pub name: String,
    pub covered_pixels: usize,
    /// Offset of this channel's coverage center from the median center of
    /// every channel, in pixels.
    pub center_offset_pixels: f64,
    /// Whether that offset looks like a pointing error rather than dither.
    /// A flagged channel is the one that bounded the crop.
    pub off_center: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum StackColorKind {
    Rgb,
    Lrgb,
    Narrowband,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "kebab-case")]
pub enum StackNarrowbandPalette {
    Sho,
    Soh,
    Hso,
    Hos,
    Osh,
    Ohs,
    Hoo,
    ForaxxSho,
    ForaxxHoo,
}

impl StackNarrowbandPalette {
    fn all(sii_available: bool) -> Vec<Self> {
        let mut palettes = if sii_available {
            vec![
                Self::Sho,
                Self::Soh,
                Self::Hso,
                Self::Hos,
                Self::Osh,
                Self::Ohs,
            ]
        } else {
            Vec::new()
        };
        palettes.extend([Self::Hoo, Self::ForaxxHoo]);
        if sii_available {
            palettes.push(Self::ForaxxSho);
        }
        palettes
    }

    fn seiza(self) -> NarrowbandPalette {
        match self {
            Self::Sho => NarrowbandPalette::Sho,
            Self::Soh => NarrowbandPalette::Soh,
            Self::Hso => NarrowbandPalette::Hso,
            Self::Hos => NarrowbandPalette::Hos,
            Self::Osh => NarrowbandPalette::Osh,
            Self::Ohs => NarrowbandPalette::Ohs,
            Self::Hoo => NarrowbandPalette::Hoo,
            Self::ForaxxSho => NarrowbandPalette::ForaxxSho,
            Self::ForaxxHoo => NarrowbandPalette::ForaxxHoo,
        }
    }

    fn requires_sii(self) -> bool {
        self.seiza().requires_sii()
    }

    pub(crate) fn label(self) -> &'static str {
        self.seiza().name()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StackColorRequest {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automatic_palette: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stars: Option<narrowband::ColorStars>,
    pub target_id: StackTarget,
    pub kind: StackColorKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub combination: Option<emission::CombinedColorRecipe>,
    #[serde(default)]
    pub palette: Option<StackNarrowbandPalette>,
    #[serde(default)]
    pub force: bool,
    /// How the composed preview is trimmed to the sky every channel covers.
    /// Absent requests keep the whole reference grid, as earlier releases did.
    #[serde(default)]
    pub crop: StackColorCrop,
    /// Optional non-destructive display pipeline. Absent requests retain the
    /// original quick-look behavior for API compatibility.
    #[serde(default)]
    pub processing: Option<StackColorProcessing>,
    /// Exact current mono artifacts to use when a role has multiple stacks.
    /// Omitted roles are resolved only when there is one usable candidate.
    #[serde(default)]
    pub input_sources: BTreeMap<StackColorRole, StackColorSourceRef>,
    /// A comet target's picture of the comet over its star field: each
    /// channel's stack made on the stars joined with its stack made on the
    /// comet. See the `comet` module.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub comet: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StackColorSourceReference")]
pub struct StackColorSourceRef {
    pub job_id: String,
    pub group_index: usize,
    pub artifact_revision: String,
}

/// Where a color build's inputs take their deconvolution and RC-Astro steps
/// from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum ColorInputProcessing {
    /// The build's own `input_deconvolutions` and `input_rc_astro`. Processing
    /// saved before this choice existed reads as this, so its builds keep
    /// their results.
    #[default]
    Own,
    /// What each input's channel card has applied to the stack the build
    /// uses, read when the build is prepared. The build's own settings are
    /// replaced with it.
    Channels,
}

impl ColorInputProcessing {
    fn is_own(&self) -> bool {
        *self == Self::Own
    }
}

/// What one channel card had applied when a build that follows the cards was
/// prepared: the settings its input ran with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StackFollowedChannelProcessing")]
pub struct FollowedChannelProcessing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub deconvolution: Option<seiza_deconvolution::DeconvolutionConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub rc_astro: Option<super::rc_astro::RcAstroProcessing>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
pub struct StackColorProcessing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub emission: Option<emission::EmissionProcessing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub narrowband: Option<narrowband::NarrowbandProcessing>,
    /// Whether the inputs' deconvolution and RC-Astro steps are the build's
    /// own or follow each channel's card.
    #[serde(default, skip_serializing_if = "ColorInputProcessing::is_own")]
    #[ts(optional, as = "Option<_>")]
    pub input_processing: ColorInputProcessing,
    /// Optional smooth background correction applied to each linear channel
    /// independently before cross-channel registration.
    #[serde(default)]
    pub background_extraction: Option<StackBackgroundExtraction>,
    /// Optional deconvolution of selected registered linear input channels,
    /// before display normalization. Empty by default: color previews never
    /// restore pixels unless the user explicitly enables a role.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub input_deconvolutions: BTreeMap<StackColorRole, seiza_deconvolution::DeconvolutionConfig>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub input_rc_astro: BTreeMap<StackColorRole, super::rc_astro::RcAstroProcessing>,
    /// BlurXTerminator and NoiseXTerminator on the color channels together:
    /// the aligned, normalized linear channels as one three-channel image,
    /// before calibration and any stretch. See `color_channel_roles`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub color_rc_astro: Option<super::rc_astro::RcAstroProcessing>,
    /// Ordered display stretches applied independently after registration and
    /// robust normalization of each physical input channel.
    #[serde(default)]
    pub input_stretches: BTreeMap<StackColorRole, Vec<super::stretch::StackStretchRequest>>,
    /// Ordered display stretches applied to the composed RGB result.
    #[serde(default)]
    pub output_stretches: Vec<super::stretch::StackStretchRequest>,
    /// Photometric color calibration against Gaia, on the registered linear
    /// channels before any stretch. RGB and LRGB requests without it get the
    /// defaults; narrowband palettes never calibrate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub color_calibration: Option<StackColorCalibration>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum StackColorProgressState {
    Pending,
    Running,
    Completed,
    Skipped,
    Reused,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum StackColorProgressPhase {
    LoadingSources,
    BackgroundPreparation,
    RegisteringSources,
    /// Joining each channel's stacks made on the comet and on the stars.
    JoiningComet,
    DeconvolvingInputs,
    RcAstroInputs,
    /// Resampling each channel onto the reference with the transform
    /// registration measured.
    AligningSources,
    NormalizingInputs,
    MeasuringContinuum,
    SubtractingContinuum,
    /// RC-Astro on the aligned color channels together.
    RcAstroColor,
    SeparatingStars,
    CalibratingColor,
    StretchingInputs,
    BalancingNarrowband,
    ComposingColor,
    StretchingOutput,
    WritingFits,
    RenderingOriginal,
    RenderingScreen,
    PublishingArtifacts,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct StackColorPhaseProgress {
    pub phase: StackColorProgressPhase,
    pub label: String,
    pub state: StackColorProgressState,
    pub completed_units: usize,
    pub total_units: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
pub struct StackColorProgress {
    pub completed_units: usize,
    pub total_units: usize,
    /// How far the units in hand have got, in units, when the work can say:
    /// an RC-Astro tool's own progress. Zero between units.
    #[serde(default)]
    pub partial_units: f64,
    pub active_phase: Option<StackColorProgressPhase>,
    pub current_role: Option<StackColorRole>,
    pub current_stage: Option<usize>,
    pub stage_count: Option<usize>,
    pub phases: Vec<StackColorPhaseProgress>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
pub struct StackColorSource {
    pub role: StackColorRole,
    pub filter_name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub exposure_group: Option<psf_guard_core::exposure_groups::ExposureGroup>,
    pub job_id: String,
    pub group_index: usize,
    pub artifact_revision: String,
    pub accepted_frames: usize,
    /// The external stacking program made this channel's stack; it records
    /// no frame count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<_>")]
    pub wbpp: bool,
    /// Integrated exposure of the channel stack, in seconds. `None` on a
    /// color artifact composed before the total was recorded.
    #[serde(default)]
    pub total_exposure_seconds: Option<f64>,
    #[serde(default)]
    pub reference_image_id: Option<ImageId>,
    #[serde(default)]
    pub sky_orientation: Option<super::StackSkyOrientation>,
    #[serde(default)]
    pub registration_transform: Option<seiza_stacking::SimilarityTransform>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
pub struct StackBackgroundProtection {
    pub reference_image_id: ImageId,
    #[serde(default)]
    pub catalog_version: Option<String>,
    #[serde(default)]
    pub object_names: Vec<String>,
    #[serde(default)]
    pub region_count: usize,
    #[serde(default)]
    pub region_fingerprint: String,
}

#[derive(Debug, Clone)]
struct ResolvedBackgroundProtection {
    summary: StackBackgroundProtection,
    regions: Vec<ProtectedRegion>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct StackColorJob {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<_>")]
    pub automatic_palette: bool,
    /// What a comet picture joins: each channel's stack made on the comet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub comet: Option<comet::ColorComet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stars: Option<narrowband::ColorStars>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub narrowband_resolution: Option<narrowband::NarrowbandResolution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub narrowband_balance: Option<seiza_compose::NarrowbandBalanceReport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub continuum: Vec<emission::ContinuumLineResult>,
    pub schema_version: u32,
    /// Built by the automatic refresh rather than asked for.
    #[serde(default)]
    pub automatic: bool,
    pub job_id: String,
    pub database_id: DatabaseId,
    pub project_id: ProjectId,
    pub target_id: StackTarget,
    pub target_name: String,
    pub kind: StackColorKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub combination: Option<emission::CombinedColorRecipe>,
    pub palette: Option<StackNarrowbandPalette>,
    pub label: String,
    /// Stable channel-family identity, independent of artifact revisions.
    #[serde(default)]
    pub source_family_key: String,
    pub state: StackJobState,
    pub phase: String,
    pub processed_channels: usize,
    pub total_channels: usize,
    #[serde(default)]
    pub progress: StackColorProgress,
    pub created_unix_seconds: i64,
    pub artifact_revision: String,
    pub cache_version: u32,
    pub stacking_version: String,
    /// The color composition the preview was made with. A preview from
    /// before PSF Guard recorded it has none, and is out of date.
    #[serde(default)]
    pub compose_version: String,
    #[serde(default)]
    pub background_version: String,
    #[serde(default)]
    pub deconvolution_version: String,
    #[serde(default)]
    pub linear_input_id: Option<String>,
    pub sources: Vec<StackColorSource>,
    #[serde(default)]
    pub crop: StackColorCrop,
    /// What the crop kept, once the composition has run. Absent while the job
    /// is queued, and for an uncropped preview, which measures no coverage.
    #[serde(default)]
    pub crop_report: Option<StackColorCropReport>,
    #[serde(default)]
    pub processing: Option<StackColorProcessing>,
    #[serde(default)]
    #[ts(type = "Partial<Record<StackColorRole, unknown[]>>")]
    pub resolved_input_stretches: BTreeMap<StackColorRole, Vec<serde_json::Value>>,
    #[serde(default)]
    pub resolved_input_deconvolutions:
        BTreeMap<StackColorRole, super::stretch::StackDeconvolutionResult>,
    #[serde(default)]
    pub resolved_input_rc_astro: BTreeMap<StackColorRole, StackColorRcAstroResult>,
    #[serde(default)]
    pub input_rc_astro_ids: BTreeMap<StackColorRole, String>,
    /// Each input's deconvolution in the cache its channel card uses, so the
    /// janitor keeps it while the build is kept.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub input_deconvolution_ids: BTreeMap<StackColorRole, String>,
    /// Where the build ran its deconvolution and RC-Astro tools: see
    /// `COLOR_CHANNEL_TOOLS_VERSION`. 0 for a build without tools, and for
    /// one from before tools ran on the channel stacks.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(optional, as = "Option<_>")]
    pub channel_tools_version: u32,
    /// For a build that follows the channel cards: what each card had
    /// applied, one entry per input, including inputs whose card had
    /// nothing. A card that has changed since makes the build out of date.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub followed_channel_processing: BTreeMap<StackColorRole, FollowedChannelProcessing>,
    /// The RC-Astro result on the color channels together, in the RC-Astro
    /// cache, so the janitor keeps it while the build is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color_rc_astro_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resolved_color_rc_astro: Option<StackColorRcAstroResult>,
    #[serde(default)]
    #[ts(type = "unknown[]")]
    pub resolved_output_stretches: Vec<serde_json::Value>,
    #[serde(default)]
    pub resolved_backgrounds: BTreeMap<StackColorRole, BackgroundFit>,
    /// Fresh pixel-solve catalog regions used to keep real extended emission
    /// out of the background samples. These are part of the cache identity.
    #[serde(default)]
    pub resolved_background_protection: BTreeMap<StackColorRole, StackBackgroundProtection>,
    /// Protected fits that failed and were retried without catalog regions.
    #[serde(default)]
    pub background_protection_fallbacks: BTreeMap<StackColorRole, String>,
    /// The solve and Gaia catalog color calibration rests on. Part of the
    /// cache identity, including RGB star calibration in a narrowband build;
    /// absent when neither branch calibrates.
    #[serde(default)]
    pub color_calibration_basis: Option<StackColorCalibrationBasis>,
    /// What color calibration did, once the composition has run.
    #[serde(default)]
    pub color_calibration: Option<StackColorCalibrationOutcome>,
    pub preview_url: String,
    pub fits_url: String,
    pub error: Option<String>,
    #[serde(default)]
    pub outdated: bool,
    #[serde(default)]
    pub outdated_reason: Option<String>,
    /// While its request is prepared: what was asked for, in a few words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preparing: Option<String>,
    /// The composition a request being prepared became.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub replaced_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct StackColorRcAstroResult {
    #[serde(flatten)]
    pub result: super::rc_astro::StackRcAstroResult,
    pub fits_url: String,
    pub stars_fits_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct StackColorAvailableRole {
    pub role: StackColorRole,
    pub filter_name: String,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct StackColorTargetAvailability {
    pub target_id: StackTarget,
    pub target_name: String,
    pub available_roles: Vec<StackColorAvailableRole>,
    pub source_candidates: Vec<StackColorSource>,
    pub ambiguous_roles: Vec<StackColorRole>,
    pub unmapped_filters: Vec<String>,
    pub rgb_available: bool,
    pub lrgb_available: bool,
    pub narrowband_palettes: Vec<StackNarrowbandPalette>,
    /// The comet whose stacks the target has, when its channels were also
    /// stacked on one: a color build can then join them with the stars.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub comet: Option<String>,
    /// The channel stacks made on the comet, apart from `source_candidates`:
    /// a stack of trailed stars cannot be registered on its stars, so a
    /// reader that does not know them must not take them as stacks of their
    /// own. PSF Studio places each by its channel's star stack.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub comet_candidates: Vec<comet::ColorCometStack>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct LatestStackColorPreviews {
    schema_version: u32,
    database_id: DatabaseId,
    project_id: ProjectId,
    updated_unix_seconds: i64,
    pub(crate) jobs: Vec<StackColorJob>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedColorInputs {
    schema_version: u32,
    input_id: String,
    #[serde(default)]
    raw_linear: bool,
    roles: Vec<StackColorRole>,
    #[serde(default)]
    registered_transforms: BTreeMap<StackColorRole, seiza_stacking::SimilarityTransform>,
    resolved_backgrounds: BTreeMap<StackColorRole, BackgroundFit>,
    #[serde(default)]
    background_protection_fallbacks: BTreeMap<StackColorRole, String>,
    resolved_deconvolutions: BTreeMap<StackColorRole, super::stretch::StackDeconvolutionResult>,
    #[serde(default)]
    resolved_rc_astro: BTreeMap<StackColorRole, StackColorRcAstroResult>,
    /// Each channel's span, white less black, that normalized it: what
    /// carries gains measured on a stack as loaded to the normalized
    /// channel. Empty in a record from before PSF Guard kept it.
    #[serde(default)]
    normalized_spans: BTreeMap<StackColorRole, f32>,
}

impl CachedColorInputs {
    /// Whether the record can calibrate its red, green and blue when a
    /// star removal emptied any of them: it then needs their spans.
    fn can_calibrate(&self) -> bool {
        !stars_removed_from_rgb(&self.resolved_rc_astro)
            || RGB_ROLES
                .iter()
                .all(|role| self.normalized_spans.contains_key(role))
    }
}

/// Whether a star removal ran on red, green or blue before calibration.
fn stars_removed_from_rgb(resolved: &BTreeMap<StackColorRole, StackColorRcAstroResult>) -> bool {
    resolved
        .iter()
        .any(|(role, rc_astro)| RGB_ROLES.contains(role) && rc_astro.result.removed_stars())
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct StackColorCatalog {
    pub schema_version: u32,
    pub database_id: DatabaseId,
    pub project_id: ProjectId,
    pub targets: Vec<StackColorTargetAvailability>,
    pub jobs: Vec<StackColorJob>,
}

#[derive(Default)]
pub(super) struct TargetSources {
    pub(super) target_name: String,
    pub(super) by_role: BTreeMap<StackColorRole, Vec<StackColorSource>>,
    unmapped_filters: Vec<String>,
    /// The channel stacks made on a comet. They are not sources of their
    /// own: a comet picture joins each with its channel's star stack.
    pub(super) comets: Vec<comet::ColorCometStack>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct PreparedColorJob {
    #[serde(default)]
    stars_plan: Option<narrowband::StarsPlan>,
    #[serde(default)]
    comet_join: Option<comet::CometJoinPlan>,
    pub(super) public: StackColorJob,
    pub(super) stack_root: PathBuf,
    background_regions: BTreeMap<StackColorRole, Vec<ProtectedRegion>>,
    rc_astro_schemas: BTreeMap<StackColorRole, Vec<(String, seiza_stacking::ExternalToolSchema)>>,
    /// Each input's RC-Astro chain in the cache its channel card uses.
    rc_astro_chains: BTreeMap<StackColorRole, Vec<String>>,
    /// The RC-Astro chain on the color channels together, with its tools'
    /// schemas. Empty when the build runs none.
    #[serde(default)]
    color_rc_astro: ColorRcAstroPlan,
    color_calibration: Option<ColorCalibrationPlan>,
}

/// What `color_rc_astro` runs: the chain's cache ids and its tools'
/// schemas, both read when the build is prepared.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct ColorRcAstroPlan {
    chain: Vec<String>,
    schemas: Vec<(String, seiza_stacking::ExternalToolSchema)>,
}

impl PreparedColorJob {
    /// Whether its prepared inputs (the registered, background-corrected
    /// channels, with any deconvolution and RC-Astro results) are cached
    /// whole, so composing reuses them.
    fn inputs_cached(&self) -> bool {
        self.public
            .linear_input_id
            .as_deref()
            .is_some_and(|input_id| {
                cached_color_inputs(
                    &self.stack_root,
                    input_id,
                    &self.public.sources,
                    &self.public.input_rc_astro_ids,
                )
                .is_some()
            })
    }

    /// Whether the composition prepares nothing at length: its inputs are
    /// cached, or every channel's deconvolution and RC-Astro result is in
    /// the cache its channel card uses (or none is set), and its RC-Astro
    /// result on the color channels is cached (or none is set).
    pub(super) fn runs_quickly(&self) -> bool {
        self.public.combination.is_none()
            && (self.inputs_cached() || self.channel_tools_cached())
            && self.color_tools_cached()
            && self.stars_plan.as_ref().is_none_or(|plan| {
                plan.rgb_preparation.as_ref().is_none_or(|preparation| {
                    super::rc_astro::rc_astro_chain_cached(
                        &self.stack_root,
                        &preparation.chain,
                        &preparation.config,
                    )
                }) && super::rc_astro::rc_astro_chain_cached(
                    &self.stack_root,
                    &plan.nebula_chain,
                    &plan.config,
                ) && (plan.rgb_chain.is_empty()
                    || super::rc_astro::rc_astro_chain_cached(
                        &self.stack_root,
                        &plan.rgb_chain,
                        plan.rgb_config.as_ref().unwrap_or(&plan.config),
                    ))
            })
    }

    fn color_tools_cached(&self) -> bool {
        self.color_rc_astro.chain.is_empty()
            || self
                .public
                .processing
                .as_ref()
                .and_then(|processing| processing.color_rc_astro.as_ref())
                .is_some_and(|config| {
                    super::rc_astro::rc_astro_chain_cached(
                        &self.stack_root,
                        &self.color_rc_astro.chain,
                        config,
                    )
                })
    }

    /// Whether every channel's tool results are cached: a card or an
    /// earlier build ran the same settings on the same stack. A channel
    /// whose whole RC-Astro chain is cached needs no deconvolution, since
    /// the chain's result already includes it.
    fn channel_tools_cached(&self) -> bool {
        let processing = self.public.processing.as_ref();
        let roles = self
            .public
            .input_deconvolution_ids
            .keys()
            .chain(self.rc_astro_chains.keys())
            .collect::<std::collections::BTreeSet<_>>();
        roles.into_iter().all(|role| {
            if let Some(chain) = self.rc_astro_chains.get(role) {
                return processing
                    .and_then(|processing| processing.input_rc_astro.get(role))
                    .is_some_and(|config| {
                        super::rc_astro::rc_astro_chain_cached(&self.stack_root, chain, config)
                    });
            }
            self.public
                .input_deconvolution_ids
                .get(role)
                .zip(processing.and_then(|processing| processing.input_deconvolutions.get(role)))
                .is_some_and(|(deconvolution_id, request)| {
                    super::stretch::deconvolution_cached(
                        &self.stack_root,
                        deconvolution_id,
                        *request,
                    )
                })
        })
    }
}

#[cfg(test)]
mod tests;
