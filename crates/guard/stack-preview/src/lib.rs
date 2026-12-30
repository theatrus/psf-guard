//! Project-scoped, per-target/per-filter stacking previews.
//!
//! PSF Guard owns frame selection and provenance. `seiza-stacking` owns
//! FITS decoding, calibration, registration, normalization, admission, and
//! ordered accumulation. Jobs are process-global and run one at a time so a
//! multi-database server cannot multiply the stacker's full-frame buffers.

pub mod activity;
pub mod artifact;
pub mod automatic;
pub mod build_set;
pub mod cache_budget;
pub mod calibration_masters;
pub mod catalog;
pub mod color;
pub mod color_calibration;
mod color_memory;
pub mod color_steps;
pub mod finished;
mod fused_channel;
pub mod host;
mod janitor;
pub mod journal;
mod line_work;
pub mod live;
pub mod made_elsewhere;
pub mod master_cleanup;
pub use live::LiveStackPreview;
use psf_stacking::ids::{ImageId, ProjectId, StackTarget, TargetId};
pub(crate) mod canvas_astrometry;
mod mono_build;
pub mod osc_bands;
pub mod processing_queue;
pub mod processing_setups;
pub mod rc_astro;
pub mod reapply;
pub mod remote_channel;
mod render;
pub mod sky;
pub mod stack_image;
pub mod stretch;
pub mod studio_flow;
pub mod studio_render;
pub mod studio_sources;
#[cfg(any(test, feature = "test-support"))]
pub mod test_host;
#[cfg(any(test, feature = "test-support"))]
pub mod test_stacks;
pub mod wbpp_queue;
pub mod wbpp_run;
pub mod wbpp_stacks;
pub mod wbpp_storage;

use crate::catalog::StackCatalog;
use crate::host::StackHost;
pub use activity::{
    cancel_stack_activity_job, get_stack_activity, move_stack_job, run_scheduled_refresh_now,
    skip_scheduled_refresh, MoveStackJobRequest, ScheduledRefreshRequest,
};
#[cfg(test)]
use activity::{name_scheduled, reapplies_not_started, without_started};
#[cfg(test)]
use build_set::{
    exclusion_reason, fallback_quality, prefer_target_filter_scores, prepare_job, start_prepared,
    Placement, Started,
};
use build_set::{prepare_channels, validate_request};
pub use build_set::{start_stack_preview_channels, start_stack_previews};
use line_work::{
    channel_key, enqueue_job, project_channels_key, submit_entry, tier_of, BuildOutput,
};
#[cfg(test)]
use line_work::{ensure_dispatching, requeue_stopped_build};
#[cfg(test)]
use mono_build::every_channel_settled;
use mono_build::{
    add_note, cancel_unfinished_groups, execute_build, job_priority, publish_build,
    render_group_previews,
};
use psf_stacking::concurrency::Stop;
#[cfg(test)]
use render::preview_needs_render;
use render::queue_preview_render;

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{
        header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE},
        StatusCode,
    },
    response::Response,
    Json,
};
use psf_guard_core::file_body::file_body;
pub(crate) use psf_guard_core::job_line::Entry;
use psf_guard_core::job_line::{DispatchRules, Lease, Tier, Turn};
pub(crate) use psf_guard_core::job_line::{Lane, LineWork, Needs, Submission, Task, Worker};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::catalog::{RouteCatalog, RouteStacks};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::exposure_groups::{ExposureGroup, ProjectExposureGroups};
use psf_guard_quality::acquisition_context::FramingResolver;
use psf_guard_quality::sequence_analysis::{
    extract_light_metrics, ImageQualityResult, SequenceAnalyzer, SequenceAnalyzerConfig,
};
use psf_stacking::db::Database;
use psf_stacking::models::AcquiredImage;
// A channel's integration, its checkpoint and the types they share live in
// `psf-stacking`, which PSF Studio builds too.
use fused_channel::Catalogs;
pub use fused_channel::{star_folder, stars_installed, FusedTelescope, KeptCanvas, StackFusion};
use psf_stacking::stacking::maps::{
    read_stack_maps, stack_maps_path_beside, write_stack_maps, StackMaps,
};
use psf_stacking::stacking::source_fingerprint;
use psf_stacking::stacking::{
    channel, execution, integrate, mosaic, orientation_source, reference, resume, temporary_tag,
    write_clipped, PlacedCometSummary, PreparedComet, PreparedFrame, PreparedGroup,
};
use psf_stacking::stacking::{gpu, method, snr};
#[cfg(test)]
use psf_stacking::stacking::{
    half_turn, half_turn_decision, impulse_filter_for, is_half_turn, rejected_decision,
    OrientationVote, SessionCosmetics,
};
use psf_stacking::stacking::{
    FinalPassProgress, StackFinalPass, StackFrameDecision, StackGpu, StackMethod, StackReference,
    StackScoringSettings, StackSkyOrientation,
};

/// The Seiza release whose stacking output this build reproduces. Stack
/// ids, checkpoints, reference scores and calibration masters key on it
/// rather than on the crate version, so a Seiza upgrade that changes no
/// output keeps every stack and master. Seiza moves it when its stacking
/// output changes, and holds it there with a test.
use psf_stacking::hosted::SEIZA_STACKING_OUTPUT_VERSION;
use psf_stacking::ids::DatabaseId;

/// The Seiza release whose color composition this build reproduces:
/// palettes, LRGB, color calibration, narrowband balance and star layers.
/// Color previews, the processing-tool runs on a color picture, and a
/// one-shot-color stack's calibration key on it, as stacks key on
/// [`SEIZA_STACKING_OUTPUT_VERSION`].
pub const SEIZA_COMPOSE_OUTPUT_VERSION: &str = seiza_compose::OUTPUT_VERSION;

/// The stretch release every stack id was built with when the card preview
/// still entered the id. Ids keep it, so a Seiza release that changes only
/// how previews render builds no stack again: Build renders the previews
/// again from each stack's FITS instead (see [`preview_needs_render`]).
const JOB_ID_STRETCH_VERSION: &str = "0.3.0";

/// Bump whenever stack admission, rendering, or persisted artifact semantics
/// change. This deliberately versions PSF Guard policy separately from Seiza.
pub(crate) const STACK_PREVIEW_CACHE_VERSION: u32 = 15;

const MAX_REQUEST_IMAGES: usize = 10_000;
const MAX_REMEMBERED_JOBS: usize = 64;
/// Queued builds are small until they run, so a project queued one channel
/// at a time may go past [`MAX_REMEMBERED_JOBS`] up to this many.
const MAX_QUEUED_JOBS: usize = 1024;
const PREVIEW_MAX_DIMENSION: u32 = 2400;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StackPreviewRequest {
    pub image_ids: Vec<ImageId>,
    /// Integrate the project’s panels on one expanded Seiza canvas per channel.
    #[serde(default)]
    pub mosaic: bool,
    #[serde(default)]
    pub accepted_only: bool,
    #[serde(default)]
    pub force: bool,
    /// Reproject the integration onto the canonical north-up, east-left grid.
    /// Off by default: a stack keeps the rotation of its reference frame, and
    /// registration already absorbs a meridian flip. Turn this on when several
    /// single-field stacks need the same north-up convention. Mosaic builds
    /// use their expanded canvas and cannot combine this option with mosaic.
    #[serde(default)]
    pub north_up: bool,
    /// How this build calibrates its lights: `auto` (default) applies the
    /// safe masters, `on` forces every buildable master including the ones
    /// auto refuses, and `off` stacks the raw frames.
    #[serde(default)]
    pub calibration: psf_stacking::calibration::CalibrationMode,
    /// Per-channel exceptions to `calibration`. A channel is one target and
    /// filter group; a channel without an entry uses `calibration`.
    #[serde(default)]
    pub calibration_overrides: Vec<CalibrationOverride>,
    /// The order frames are integrated in, which decides what the progressive
    /// signal-to-noise curve answers. `capture` (default) is chronological and
    /// asks whether another night would help; `quality` puts the best-graded
    /// frames first and asks which of these frames are worth keeping.
    #[serde(default)]
    pub order: snr::StackFrameOrder,
    /// The caller's scoring overrides (penalty scales, absolute reject
    /// limits). Frame exclusion keys off the same reject recommendations
    /// every other scoring surface shows, so the preview must score with
    /// the same settings — otherwise a satellite penalty of 0 would stop
    /// rejections everywhere while the stack still silently dropped the
    /// trailed frames. The job records and hashes the normalized settings so
    /// callers can tell whether a remembered result matches their policy.
    #[serde(default)]
    pub scoring: psf_guard_quality::sequence_analysis::overrides::ScoringOverrideQuery,
    /// How the frames integrate. Omitted uses the server's stacking
    /// method, set on the Stacking settings page.
    #[serde(default)]
    pub method: Option<StackMethod>,
    /// The display pipeline a target's first color preview gets once this
    /// build leaves none of its channels waiting. Omitted, a build only
    /// rebuilds the color previews already composed for the target.
    #[serde(default)]
    pub color_defaults: Option<color::StackColorProcessing>,
    /// Build only this channel of the request's images. The rest of the
    /// images still teach it the pier-side mapping, so a channel built alone
    /// is the same build as the one Build stacks queues for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<StackChannelKey>,
}

/// One channel of a request: a target, a filter, and an exposure group when
/// the project splits them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StackChannelKey {
    pub target_id: StackTarget,
    pub filter_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_group_key: Option<String>,
}

impl StackChannelKey {
    fn matches(
        &self,
        target_id: StackTarget,
        filter_name: &str,
        exposure_group_key: Option<&str>,
    ) -> bool {
        self.target_id == target_id
            && self.filter_name == filter_name
            && self.exposure_group_key.as_deref() == exposure_group_key
    }
}

/// One channel's calibration mode, overriding the request-wide choice.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationOverride {
    pub target_id: StackTarget,
    #[serde(default)]
    pub filter_name: String,
    #[serde(default)]
    pub exposure_group_key: Option<String>,
    pub calibration: psf_stacking::calibration::CalibrationMode,
}

impl StackPreviewRequest {
    /// The mode one channel stacks under: its override, or the request-wide
    /// mode.
    fn calibration_for(
        &self,
        target_id: StackTarget,
        filter_name: &str,
        exposure_group_key: Option<&str>,
    ) -> psf_stacking::calibration::CalibrationMode {
        self.calibration_overrides
            .iter()
            .find(|entry| {
                entry.target_id == target_id
                    && entry.filter_name == filter_name
                    && entry.exposure_group_key.as_deref() == exposure_group_key
            })
            .map(|entry| entry.calibration)
            .unwrap_or(self.calibration)
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackPreviewImageSize {
    #[default]
    Screen,
    Original,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct StackPreviewImageQuery {
    #[serde(default)]
    pub size: StackPreviewImageSize,
    #[serde(default)]
    pub live: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum StackJobState {
    Queued,
    Running,
    Completed,
    Failed,
    /// Stopped on request. Whatever the job had built is discarded; the
    /// project's last successful previews are left alone.
    Cancelled,
    /// Asked for and in the line, but not yet read: its frames, scores and
    /// calibration are being worked out off the request that queued it.
    Preparing,
    /// Prepared into the builds `replaced_by` names, which a client follows.
    Replaced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum StackGroupState {
    Queued,
    Running,
    Ready,
    Skipped,
    Error,
    /// Stopped before this channel finished, on request.
    Cancelled,
}

/// What a channel's stack made on a comet followed, and how well.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct StackGroupComet {
    /// The comet's name in the minor-body catalog.
    pub name: String,
    /// Where the track put the nucleus in the reference frame, and how far
    /// the comet moved there each hour, in the reference's pixels. Absent
    /// until the track is placed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_nucleus: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pixels_per_hour: Option<(f64, f64)>,
    /// Whether the track is as seen from the site in the reference's
    /// headers; from Earth's centre otherwise.
    #[serde(default)]
    pub from_site: bool,
    /// The median distance between each frame's nucleus and the
    /// reference's once moved, in pixels: how closely the frames followed
    /// the comet. Absent until frames are measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub median_nucleus_offset: Option<f64>,
    /// How many admitted frames had their nucleus measured.
    #[serde(default)]
    pub measured_frames: usize,
    /// Where the comet lies in the published stack, as its FITS headers
    /// record it (`CMTNUCX` and the rest).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stacked: Option<psf_stacking::comet::StackedComet>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct StackInputImage {
    pub image_id: ImageId,
    pub grading_status: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct StackGroupStatus {
    pub index: usize,
    /// Catalog target ID, or the negative project ID for an integrated mosaic.
    pub target_id: StackTarget,
    pub target_name: String,
    pub filter_name: String,
    #[serde(default)]
    pub exposure_group: Option<ExposureGroup>,
    pub state: StackGroupState,
    #[serde(default)]
    pub phase: String,
    pub total_candidates: usize,
    pub eligible_frames: usize,
    pub quality_excluded: usize,
    pub missing_files: usize,
    /// Frames left out because they cannot be calibrated properly: no
    /// matching flat, no bias or dark, or flats past the age limit, where
    /// the library holds such frames for their sensor. Each frame's reason
    /// is on its decision.
    #[serde(default)]
    pub calibration_excluded: usize,
    pub processed_frames: usize,
    pub accepted_frames: usize,
    pub rejected_frames: usize,
    /// Frames restored from a saved accumulator instead of being registered
    /// and integrated again. Zero for a from-scratch build.
    #[serde(default)]
    pub reused_frames: usize,
    /// Why a checkpoint that existed could not be extended, when that
    /// happened. Absent for a resumed build and for a first build.
    #[serde(default)]
    pub resume_note: Option<String>,
    #[serde(default)]
    pub output_channels: usize,
    #[serde(default)]
    pub sky_orientation: Option<StackSkyOrientation>,
    pub reference_image_id: Option<ImageId>,
    /// What color calibration did for a one-shot-color stack's preview.
    /// The stack's FITS stays as integrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color_calibration: Option<color_calibration::StackColorCalibrationOutcome>,
    /// The solve and Gaia catalog that calibration rested on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color_calibration_basis: Option<color_calibration::StackColorCalibrationBasis>,
    /// Why the calibrated preview is out of date, worked out when the stack
    /// is served: a new solve or Gaia catalog since. Never stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color_calibration_outdated: Option<String>,
    /// The Seiza stretch release that rendered the card preview. Absent on
    /// a manifest written before it was recorded, whose preview
    /// [`JOB_ID_STRETCH_VERSION`] rendered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview_stretch_version: Option<String>,
    /// Set each time the card preview is rendered again from the stack's
    /// FITS. The page adds it to the preview's address, so a browser fetches
    /// the new image while the stack keeps its artifact revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview_revision: Option<String>,
    /// A temporary display of the running accumulator, separate from the finished stack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub live_preview: Option<LiveStackPreview>,
    /// The stretch release at which rendering the card preview again from
    /// the FITS failed. No Build tries again until the release changes or
    /// the stack is rebuilt; the card's note says why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview_render_failed: Option<String>,
    pub total_exposure_seconds: f64,
    pub preview_url: Option<String>,
    pub fits_url: Option<String>,
    /// The progressive signal-to-noise curve this build measured, and what it
    /// reads as. Absent until the build has passed its first checkpoint.
    #[serde(default)]
    pub snr: Option<snr::ProgressiveSnr>,
    /// Where the curve is published as JSON, beside the stack's own FITS.
    #[serde(default)]
    pub snr_url: Option<String>,
    /// Where the final rejection pass is, while it runs. The frame counts
    /// above are complete by then, so this is what still moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub final_pass: Option<FinalPassProgress>,
    /// The calibration master being built for this channel, while one is.
    /// A value this build cannot read, such as the older shape a stopped
    /// build saved, reads as none rather than failing the whole manifest.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_master_progress"
    )]
    #[ts(optional)]
    pub calibration_progress: Option<psf_stacking::calibration::MasterBuildProgress>,
    pub error: Option<String>,
    #[serde(default)]
    pub calibration: psf_stacking::calibration::AppliedCalibration,
    #[serde(default)]
    pub input_images: Vec<StackInputImage>,
    pub frames: Vec<StackFrameDecision>,
    /// The comet a stack made on one followed. Absent for a stack made on
    /// the stars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub comet: Option<StackGroupComet>,
    /// The telescopes' stacks this one is fused from. Absent for a stack of
    /// all the frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub fusion: Option<StackFusion>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct StackPreviewJob {
    pub schema_version: u32,
    pub job_id: String,
    pub database_id: DatabaseId,
    pub project_id: ProjectId,
    pub state: StackJobState,
    pub accepted_only: bool,
    pub created_unix_seconds: i64,
    #[serde(default)]
    pub artifact_revision: String,
    #[serde(default)]
    pub cache_version: u32,
    pub stacking_version: String,
    /// The order every group integrated its frames in.
    #[serde(default)]
    pub order: snr::StackFrameOrder,
    /// Fully populated scoring settings used for frame admission. Manifests
    /// written before this field existed used the calibrated defaults.
    #[serde(default)]
    pub scoring: StackScoringSettings,
    /// How every group integrated its frames. `None` only on a manifest
    /// written before the method could be chosen, with Seiza 0.18: such a
    /// stack is out of date whatever the method now is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub method: Option<StackMethod>,
    pub groups: Vec<StackGroupStatus>,
    pub error: Option<String>,
    /// See [`StackPreviewRequest::color_defaults`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color_defaults: Option<color::StackColorProcessing>,
    /// Built by the automatic refresh rather than asked for. Such a build
    /// steps aside for one the user starts.
    #[serde(default)]
    pub automatic: bool,
    /// While preparing: what was asked for, in a few words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preparing: Option<String>,
    /// Once prepared: the builds this request became, already queued,
    /// running or finished.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub replaced_by: Vec<String>,
}

/// The scoring snapshot a request's overrides make.
fn scoring_from_overrides(
    overrides: &psf_guard_quality::sequence_analysis::overrides::ScoringOverrideQuery,
) -> StackScoringSettings {
    let mut config = SequenceAnalyzerConfig::default();
    overrides.apply_to(&mut config);
    // The analyzer's own normalization, so the snapshot recorded on the
    // artifact is exactly what scored its frames.
    let config = config.normalized();
    StackScoringSettings {
        penalty_satellite: config.penalty_scales.satellite,
        penalty_pointing: config.penalty_scales.pointing,
        penalty_temporal: config.penalty_scales.temporal,
        penalty_hfr_rise: config.penalty_scales.hfr_rise,
        penalty_star_loss: config.penalty_scales.star_loss,
        hfr_reject_above: config.hfr_reject_above,
        star_count_reject_below: config.star_count_reject_below,
        star_source: config.star_source,
    }
}

/// Put a scoring snapshot in force on an analyzer's configuration.
fn apply_scoring(scoring: &StackScoringSettings, config: &mut SequenceAnalyzerConfig) {
    config.penalty_scales.satellite = scoring.penalty_satellite;
    config.penalty_scales.pointing = scoring.penalty_pointing;
    config.penalty_scales.temporal = scoring.penalty_temporal;
    config.penalty_scales.hfr_rise = scoring.penalty_hfr_rise;
    config.penalty_scales.star_loss = scoring.penalty_star_loss;
    config.hfr_reject_above = scoring.hfr_reject_above;
    config.star_count_reject_below = scoring.star_count_reject_below;
    config.star_source = scoring.star_source;
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct LatestStackPreviewGroup {
    pub job_id: String,
    pub artifact_revision: String,
    pub accepted_only: bool,
    pub created_unix_seconds: i64,
    #[serde(default)]
    pub cache_version: u32,
    /// The order used to build this persisted artifact. Old indices default
    /// to capture order, which was the only order available before this field.
    #[serde(default)]
    pub order: snr::StackFrameOrder,
    /// Scoring settings used for this artifact. Old indices used calibrated
    /// defaults, represented by the type's default value.
    #[serde(default)]
    pub scoring: StackScoringSettings,
    /// How this artifact integrated its frames. `None` only on an index
    /// written before the method could be chosen, with Seiza 0.18.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub method: Option<StackMethod>,
    /// Set when the external stacking program made this stack and PSF Guard
    /// only took it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub wbpp: Option<wbpp_stacks::WbppStackSource>,
    /// Set when this stack is one channel split from a one-shot-color
    /// stack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub osc: Option<osc_bands::OscBandSource>,
    /// The default View setup being applied to this stack, or why that
    /// failed. The server works it out for each answer; the index on disk
    /// leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_setup: Option<stretch::DefaultSetupStatus>,
    pub group: StackGroupStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct LatestStackPreviews {
    pub schema_version: u32,
    pub database_id: DatabaseId,
    pub project_id: ProjectId,
    pub updated_unix_seconds: i64,
    pub groups: Vec<LatestStackPreviewGroup>,
}

impl StackGroupStatus {
    /// Leave out what only the server reads. Each frame's registered mapping
    /// holds its background normalization tiles, about 11 KB a frame; the
    /// final pass and the sky coverage read them from the stored job, and
    /// the page never does.
    fn strip_for_client(&mut self) {
        for frame in &mut self.frames {
            frame.registered_mapping = None;
        }
        // Integrated mosaics use the negative project ID. Correct old saved
        // curves when serving them, without discarding their stacked pixels.
        if self.target_id.is_mosaic()
            && let Some(curve) = self.snr.take()
        {
            self.snr = Some(snr::ProgressiveSnr::for_mosaic(curve.order, curve.points));
            if let Some(url) = &mut self.snr_url
                && !url.contains("snr_model=")
            {
                url.push_str(if url.contains('?') { "&" } else { "?" });
                url.push_str("snr_model=mosaic-coverage-1");
            }
        }
    }
}

impl StackPreviewJob {
    /// The job as a reply sends it: the page polls a running job every
    /// second, and with its frame mappings a 122-frame stack ran to 1.1 MB.
    pub fn for_client(mut self) -> Self {
        self.groups
            .iter_mut()
            .for_each(StackGroupStatus::strip_for_client);
        self
    }
}

impl LatestStackPreviews {
    /// The index as a reply sends it, without each frame's mapping.
    pub fn for_client(mut self) -> Self {
        for latest in &mut self.groups {
            latest.group.strip_for_client();
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum StackActivityKind {
    Mono,
    Color,
    /// A stretch, deconvolution or RC-Astro run on a finished stack.
    Processing,
}

/// Work done and to do in one channel, in frame reads: the live pass reads
/// each eligible frame once, and a final pass reads each admitted frame once
/// more and integrates it, weighed as a second read. Until the final pass starts its size is estimated from the
/// eligible frames, so the share only steps forward when frames drop out.
/// `Master flat L · reading frame 12/40`, or `Master dark · integrating
/// frame 3/8`: the master, Seiza's stage, and the step under way.
fn lenient_master_progress<'de, D>(
    deserializer: D,
) -> Result<Option<psf_stacking::calibration::MasterBuildProgress>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

fn master_progress_label(progress: &psf_stacking::calibration::MasterBuildProgress) -> String {
    use psf_stacking::calibration::CalibrationKind;
    let mut label = format!(
        "Master {}",
        match progress.kind {
            CalibrationKind::Bias => "bias",
            CalibrationKind::Dark => "dark",
            CalibrationKind::DarkFlat => "dark flat",
            CalibrationKind::Flat => "flat",
        }
    );
    if matches!(
        progress.kind,
        CalibrationKind::Flat | CalibrationKind::DarkFlat
    ) && let Some(filter) = &progress.filter
    {
        label.push(' ');
        label.push_str(filter);
    }
    use psf_stacking::calibration::MasterBuildStage;
    let what = match progress.stage {
        MasterBuildStage::Read => "reading frame",
        MasterBuildStage::Reread => "rereading kept frame",
        MasterBuildStage::Integrate => "integrating frame",
        MasterBuildStage::Combine => "combining tile",
    };
    let step = (progress.done + 1).min(progress.total);
    label.push_str(&format!(" · {what} {step}/{}", progress.total));
    label
}

fn group_work(group: &StackGroupStatus, reintegrates: bool) -> (usize, usize) {
    // Matching and building calibration masters weighs as one pass over the
    // frames, and so does registering them. The final pass is estimated
    // until it has started.
    let expected = |lights: usize| {
        let estimate = if reintegrates && lights >= 3 {
            2 * lights
        } else {
            0
        };
        2 * lights + estimate
    };
    if group.state == StackGroupState::Skipped {
        return (0, 0);
    }
    let Some(fusion) = &group.fusion else {
        let lights = group.eligible_frames;
        let total = group
            .final_pass
            .map_or_else(|| expected(lights), |pass| 2 * lights + pass.total());
        let done = match group.state {
            StackGroupState::Ready => total,
            _ => lights_done(group, lights, group.processed_frames),
        };
        return (done, total);
    };
    // Each telescope's lights are stacked in turn.
    let mut total = 0;
    let mut done = 0;
    for (at, telescope) in fusion.telescopes.iter().enumerate() {
        let lights = telescope.image_ids.len();
        let mut weight = expected(lights);
        match fusion.stacking {
            Some(stacking) if stacking == at => {
                if let Some(pass) = group.final_pass {
                    weight = 2 * lights + pass.total();
                }
                let before = fusion.lights_before(at);
                done += lights_done(group, lights, group.processed_frames.saturating_sub(before));
            }
            Some(stacking) if stacking < at => {}
            None if group.state != StackGroupState::Ready && group.processed_frames == 0 => {}
            _ => done += weight,
        }
        total += weight;
    }
    (done, total)
}

/// The work done on the `lights` being stacked, `processed` of which are
/// registered.
fn lights_done(group: &StackGroupStatus, lights: usize, processed: usize) -> usize {
    // Calibration is settled once the channel is past it, whether masters
    // were built, found in the cache, or not wanted.
    let calibrated = match group.state {
        StackGroupState::Queued => 0,
        StackGroupState::Running if group.phase == "calibration" => group
            .calibration_progress
            .as_ref()
            .map_or(0, |master| (master.share() * lights as f64) as usize),
        _ => lights,
    };
    calibrated
        + match group.final_pass {
            Some(pass) => lights + pass.done().min(pass.total()),
            None => processed.min(lights),
        }
}

/// One queued or running stack build, described well enough for a header
/// indicator and for a panel to re-attach to a job it did not start.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct StackActivityEntry {
    pub kind: StackActivityKind,
    pub job_id: String,
    pub database_id: DatabaseId,
    pub project_id: ProjectId,
    /// The target of the work in flight, when it has one target: the header
    /// links the row to its stacks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_id: Option<StackTarget>,
    pub state: StackJobState,
    /// Target and channel of the work in flight.
    pub label: String,
    /// Short phase text, for example `Registering frames`.
    pub detail: String,
    pub processed_units: usize,
    pub total_units: usize,
    pub created_unix_seconds: i64,
    /// Started by the automatic refresh, not by a person.
    #[serde(default)]
    pub automatic: bool,
    /// Place in the line of waiting builds, 0 next; `None` once running.
    #[serde(default)]
    pub queue_position: Option<usize>,
    /// The progress in words, when the units alone would mislead: the
    /// final rejection pass reads frames the live pass already counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub progress_label: Option<String>,
    /// What a processing run does and where it stands; only on
    /// `processing` entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub processing: Option<processing_queue::ProcessingActivity>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct StackActivity {
    pub schema_version: u32,
    pub active: Vec<StackActivityEntry>,
    /// Automatic refreshes, soonest first: those still settling, and those
    /// due and `waiting` for the worker. They become builds in `active` when
    /// they start.
    #[serde(default)]
    pub scheduled: Vec<ScheduledRefreshView>,
    /// Processing being re-applied to refreshed stacks that waits for its
    /// turn, out of the line until the worker is free.
    #[serde(default)]
    pub waiting_reapplies: Vec<WaitingReapplyView>,
}

/// A waiting automatic refresh, with the names a person reads.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "ScheduledRefresh")]
pub struct ScheduledRefreshView {
    pub database_id: DatabaseId,
    pub database_name: String,
    pub project_id: Option<ProjectId>,
    /// `None` for a whole-database refresh, or a project that is gone.
    pub project_name: Option<String>,
    /// `arrival`, `sync` or `grade`.
    pub reason: automatic::RefreshReason,
    pub due_in_seconds: u64,
    /// The channels it expects to restack, then the ones it will stack for
    /// the first time, as people read them. A refresh that expects to do
    /// nothing is not listed.
    pub channels: Vec<String>,
    /// Due, and waiting for the worker rather than settling.
    #[serde(default)]
    pub waiting: bool,
    /// What it waits for, in words that fit "Waiting for …": a person's
    /// work, such as `a stack build`, or the build holding the worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub waiting_for: Option<String>,
}

/// Processing re-applied to a refreshed stack, or the default View setup for
/// a channel's first stack, waiting for its turn.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "WaitingReapply")]
pub struct WaitingReapplyView {
    pub database_id: DatabaseId,
    pub project_id: ProjectId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_id: Option<StackTarget>,
    /// The channel, such as `M44 · R`.
    pub label: String,
    /// Following a build a person started: their work, not automatic.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<_>")]
    pub personal: bool,
    /// The default View setup's name, when it is that setup that waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_setup: Option<String>,
    /// What it waits for, in words that fit "Waiting for …".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub waiting_for: Option<String>,
}

fn channel_label(target_name: &str, filter_name: &str) -> String {
    if filter_name.is_empty() {
        target_name.to_string()
    } else if target_name.is_empty() {
        // A composition still being prepared has not read its target yet.
        filter_name.to_string()
    } else {
        format!("{target_name} · {filter_name}")
    }
}

fn mono_activity(job: &StackPreviewJob) -> StackActivityEntry {
    let pending = job.groups.iter().find(|group| group_in_flight(group));
    let label = match pending {
        _ if job.state == StackJobState::Preparing => job
            .preparing
            .clone()
            .unwrap_or_else(|| "Stack build".into()),
        Some(group) => {
            let mut base = channel_label(&group.target_name, &group.filter_name);
            if let Some(exposure_group) = &group.exposure_group {
                base.push_str(" · ");
                base.push_str(&exposure_group.label);
            }
            let remaining = job
                .groups
                .iter()
                .filter(|entry| entry.index != group.index && group_in_flight(entry))
                .count();
            if remaining > 0 {
                format!("{base} +{remaining} more")
            } else {
                base
            }
        }
        None => format!("{} channels", job.groups.len()),
    };
    let detail = match pending {
        _ if job.state == StackJobState::Preparing => {
            "Reading frames and matching calibration".to_string()
        }
        Some(group) if group.phase == PHASE_RENDER_QUEUED => {
            "Waiting to render preview".to_string()
        }
        Some(group) if group.state == StackGroupState::Queued => "Waiting for stacker".to_string(),
        Some(group) => match group.phase.as_str() {
            "calibration" => "Building calibration masters".to_string(),
            "rendering" => "Rendering preview".to_string(),
            phase
                if phase.starts_with("Rejecting transients:")
                    || phase.starts_with(PHASE_FUSING) =>
            {
                phase.to_string()
            }
            _ => "Registering frames".to_string(),
        },
        None => "Preparing stack".to_string(),
    };
    let detail = match pending.and_then(|group| group.fusion.as_ref()?.being_stacked()) {
        Some(telescope) => format!("{}: {detail}", telescope.label),
        None => detail,
    };
    let reintegrates = job
        .method
        .is_none_or(|method| method.final_pass == StackFinalPass::Reintegrate);
    let (processed_units, total_units) = job
        .groups
        .iter()
        .map(|group| group_work(group, reintegrates))
        .fold((0, 0), |(done, total), (group_done, group_total)| {
            (done + group_done, total + group_total)
        });
    // What a person reads: frames while registering, then where the final
    // pass is.
    let progress_label = pending.and_then(|group| match group.final_pass {
        _ if group.state == StackGroupState::Running && group.phase == "calibration" => group
            .calibration_progress
            .as_ref()
            .map(master_progress_label),
        Some(pass) if group.state == StackGroupState::Running => Some(format!(
            "Rejecting transients · pass {}/{} · frame {}/{}",
            pass.pass, pass.passes, pass.frame, pass.frames
        )),
        _ if group.state == StackGroupState::Running && group.eligible_frames > 0 => Some(format!(
            "{}/{} frames",
            group.processed_frames.min(group.eligible_frames),
            group.eligible_frames
        )),
        _ => None,
    });
    // The group in flight, or the job's only target when nothing is.
    let target_id = pending.map(|group| group.target_id).or_else(|| {
        let first = job.groups.first()?.target_id;
        job.groups
            .iter()
            .all(|group| group.target_id == first)
            .then_some(first)
    });
    StackActivityEntry {
        kind: StackActivityKind::Mono,
        job_id: job.job_id.clone(),
        database_id: job.database_id.clone(),
        project_id: job.project_id,
        target_id,
        state: job.state,
        label,
        detail,
        processed_units,
        total_units,
        created_unix_seconds: job.created_unix_seconds,
        automatic: job.automatic,
        queue_position: None,
        progress_label,
        processing: None,
    }
}

fn color_activity(job: &color::StackColorJob) -> StackActivityEntry {
    // Hundredths of a unit, so an RC-Astro tool's own progress moves the
    // line's percent between units.
    let (processed_units, total_units) = if job.progress.total_units > 0 {
        let partial = (job.progress.partial_units * 100.0).round().max(0.0) as usize;
        (
            (job.progress.completed_units * 100 + partial).min(job.progress.total_units * 100),
            job.progress.total_units * 100,
        )
    } else {
        (job.processed_channels, job.total_channels)
    };
    let running = job.state == StackJobState::Running;
    StackActivityEntry {
        kind: StackActivityKind::Color,
        job_id: job.job_id.clone(),
        database_id: job.database_id.clone(),
        project_id: job.project_id,
        target_id: Some(job.target_id),
        state: job.state,
        label: channel_label(&job.target_name, &job.label),
        detail: if job.phase.is_empty() {
            "Composing color".to_string()
        } else {
            job.phase.clone()
        },
        processed_units,
        total_units,
        created_unix_seconds: job.created_unix_seconds,
        automatic: job.automatic,
        queue_position: None,
        // What it is doing, as `H-alpha: BlurXTerminator (42%)`: step counts
        // say nothing while one tool runs for minutes.
        progress_label: running.then(|| {
            if job.phase.is_empty() {
                "Composing color".to_string()
            } else {
                job.phase.clone()
            }
        }),
        processing: None,
    }
}

pub struct StackPreviewManager<S: StackHost> {
    jobs: Mutex<HashMap<String, StackPreviewJob>>,
    color_jobs: Mutex<HashMap<String, color::StackColorJob>>,
    artifact_jobs: Mutex<HashMap<String, artifact::ArtifactSearchJob>>,
    latest_write: Mutex<()>,
    /// The line builds, compositions and processing runs wait in, and the
    /// worker they share. A color composition a person asked for that
    /// prepares nothing at length runs in its quick lane, beside the worker
    /// rather than behind it.
    line: psf_guard_core::job_line::JobLine<S>,
    /// What a server stop interrupted, for the journal's last write.
    stop_record: journal::StopRecord,
    /// One look at a time for a re-apply to start.
    reapply_looks: reapply::Looks,
    /// Queuing a re-apply's run and recording it, as one step.
    reapply_starts: reapply::Starts,
    /// Whether the journal put back what waited before the restart.
    journal_restored: journal::Restored,
    /// Builds a restart could not prepare yet, retried for a while.
    deferred_restores: journal::DeferredRestores,
    /// Stretch, deconvolution and RC-Astro runs waiting in the line or
    /// running, by run id. The journal keeps them through the line's
    /// journal records.
    processing: Mutex<HashMap<String, processing_queue::ProcessingRun>>,
    /// Processing carried to refreshed stacks and waiting to run again, or
    /// running, by channel.
    reapplies: Mutex<HashMap<String, reapply::Reapply>>,
    /// Re-applies stopped to make way for a person's work, which wait again.
    yielded: Mutex<HashSet<String>>,
    /// Processing runs computing now, their progress, and failures kept for
    /// the next poll.
    stretch_runs: stretch::StretchRuns,
    /// Builds a person asked for that wait to be prepared, in click order.
    preparing: build_set::PreparationLine<S>,
    /// Splits of one-shot-color stacks a person started by choosing a mode,
    /// and the projects whose build is publishing its cards.
    osc_splits: osc_bands::OscSplitLine<S>,
    /// PSF Studio pictures the server prepares and renders.
    pub studio_renders: studio_render::StudioRenderLine<S>,
    /// The longest the next turn is kept for a person's re-apply that has
    /// not joined the line yet, once that turn holds anything up.
    turn_held_for: std::time::Duration,
}

impl<S: StackHost> StackPreviewManager<S> {
    pub fn new() -> Self {
        Self {
            jobs: Mutex::new(HashMap::new()),
            color_jobs: Mutex::new(HashMap::new()),
            artifact_jobs: Mutex::new(HashMap::new()),
            latest_write: Mutex::new(()),
            line: psf_guard_core::job_line::JobLine::new(),
            stop_record: journal::StopRecord::default(),
            reapply_looks: reapply::Looks::default(),
            reapply_starts: reapply::Starts::default(),
            journal_restored: journal::Restored::default(),
            deferred_restores: journal::DeferredRestores::default(),
            stretch_runs: stretch::StretchRuns::default(),
            processing: Mutex::new(HashMap::new()),
            reapplies: Mutex::new(HashMap::new()),
            yielded: Mutex::new(HashSet::new()),
            preparing: build_set::PreparationLine::default(),
            osc_splits: osc_bands::OscSplitLine::default(),
            studio_renders: studio_render::StudioRenderLine::default(),
            turn_held_for: reapply::TURN_HELD_FOR,
        }
    }

    /// Hold a place in the line for a request still being prepared: a
    /// person's ahead of automatic work. The work it becomes takes the
    /// place.
    fn hold_place(&self, job_id: &str, holds: Vec<String>, automatic: bool) {
        self.line.hold_place(job_id, holds, tier_of(automatic));
    }

    /// Give up a place a request held, unless work took it.
    fn release_place(&self, job_id: &str) {
        self.line.release_place(job_id);
    }

    /// Whether the job runs, or waits to run, in the quick lane.
    fn is_quick(&self, job_id: &str) -> bool {
        self.line.lane_of(job_id) == Some(Lane::Quick)
    }

    /// Move a waiting build to `position` in the line (0 is next), clamped to
    /// the line. False when the build is not waiting.
    pub fn move_in_line(&self, job_id: &str, position: usize) -> bool {
        self.line.move_to(job_id, position)
    }

    fn line_position(&self, job_id: &str) -> Option<usize> {
        self.line.position(job_id)
    }

    pub fn get(&self, job_id: &str) -> Option<StackPreviewJob> {
        self.jobs.lock().unwrap().get(job_id).cloned()
    }

    /// Track a job about to be queued, with a new stop flag.
    fn track_job(&self, job_id: &str) -> Stop {
        self.line.track(job_id)
    }

    fn forget_job(&self, job_id: &str) {
        self.line.forget(job_id);
    }

    /// Forget a job's stop flag and journal record, but only while the flag
    /// is still this task's. A refresh that resumes a stopped build asks for
    /// the same job id, so the stopped task, finishing late, must not clear
    /// the new one's flag.
    fn forget_job_of(&self, job_id: &str, flag: &Stop) {
        self.line.forget_if_current(job_id, flag);
    }

    fn remember_origin(&self, job_id: &str, origin: journal::JournaledStackJob) {
        self.line.set_journal(job_id, &origin);
    }

    fn job_state(&self, job_id: &str) -> Option<StackJobState> {
        self.jobs
            .lock()
            .unwrap()
            .get(job_id)
            .map(|job| job.state)
            .or_else(|| {
                self.color_jobs
                    .lock()
                    .unwrap()
                    .get(job_id)
                    .map(|job| job.state)
            })
            .or_else(|| self.processing_state(job_id))
    }

    /// Every build and processing run still queued or running, as it was
    /// asked for, in the order it will run: running first, then the line.
    pub fn journal_entries(&self) -> Vec<journal::JournaledStackJob> {
        let mut entries = self.ordered_origins();
        let Some(stopped) = self.stop_record.interrupted() else {
            return entries.into_iter().map(|(_, origin)| origin).collect();
        };
        // A build the stop interrupted comes back unless it finished first.
        // One that stopped at its checkpoint was not cut off, so it does not
        // count against its attempts; one still running would be. A
        // processing run has no checkpoint: one the stop found running lost
        // the step in hand, so it keeps the running mark the stop wrote. A
        // request prepared before the stop reached it comes back as the
        // builds it became, which are journaled themselves.
        let mut kept = Vec::with_capacity(stopped.len() + entries.len());
        for (job_id, mut origin) in stopped {
            let state = self.job_state(&job_id);
            if matches!(
                state,
                Some(StackJobState::Completed | StackJobState::Failed | StackJobState::Replaced)
            ) {
                continue;
            }
            if !origin.is_processing() {
                origin.set_running(state == Some(StackJobState::Running));
            }
            entries.retain(|(entry_id, _)| entry_id != &job_id);
            kept.push(origin);
        }
        kept.extend(entries.into_iter().map(|(_, origin)| origin));
        kept
    }

    fn ordered_origins(&self) -> Vec<(String, journal::JournaledStackJob)> {
        let origins = self.line.journals::<journal::JournaledStackJob>();
        let running = |job_id: &str| self.job_state(job_id) == Some(StackJobState::Running);
        let mut entries = origins
            .into_iter()
            .map(|(job_id, origin)| {
                let rank = if running(&job_id) {
                    (0, 0)
                } else {
                    (1, self.line_position(&job_id).unwrap_or(usize::MAX))
                };
                (rank, job_id, origin)
            })
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
        entries
            .into_iter()
            .map(|(rank, job_id, mut origin)| {
                origin.set_running(rank.0 == 0);
                (job_id, origin)
            })
            .collect()
    }

    /// Stop every build for a server stop. A running build checkpoints the
    /// frames it integrated and a waiting one leaves the line; the journal
    /// puts all of them back on the next start. A running RC-Astro tool is
    /// killed rather than waited for; the journal, written first, marks its
    /// run as cut off, and the chain resumes from its last finished step.
    pub fn stop_for_shutdown(&self) {
        let interrupted = self.ordered_origins();
        self.stop_record.begin(interrupted);
        for job_id in self.line.tracked_ids() {
            self.request_cancel(&job_id);
        }
    }

    /// Ask a queued or running job to stop. Returns false when the job is not
    /// in flight, which includes a job that already finished.
    pub fn request_cancel(&self, job_id: &str) -> bool {
        // A split of one-shot-color stacks has its own runner, outside the
        // line.
        if self.osc_splits.stop(job_id) {
            return true;
        }
        // So do a Studio picture's preparation and its render.
        if self.studio_renders.stop(job_id) {
            return true;
        }
        // A build that has ended has nothing to stop, though its flag may
        // not be forgotten yet.
        if matches!(
            self.job_state(job_id),
            Some(
                StackJobState::Completed
                    | StackJobState::Failed
                    | StackJobState::Cancelled
                    | StackJobState::Replaced
            )
        ) {
            return false;
        }
        let Some(flag) = self.line.stop_flag(job_id) else {
            return false;
        };
        flag.request();
        // A build still being prepared has nothing to stop: it ends now, and
        // what its preparation finds is dropped. A restart does not bring it
        // back; a server stop journaled it before asking it to stop.
        let mut ended = false;
        self.update(job_id, |job| {
            if job.state == StackJobState::Preparing {
                job.state = StackJobState::Cancelled;
                job.preparing = None;
                ended = true;
            }
        });
        self.update_color(job_id, |job| {
            if job.state == StackJobState::Preparing {
                job.state = StackJobState::Cancelled;
                job.preparing = None;
                job.phase = "Stopped before composing".into();
                ended = true;
            }
        });
        if ended {
            self.line.clear_journal(job_id);
            self.release_place(job_id);
        }
        // A person's Stop wins over a preemption: the work ends stopped
        // rather than going back in the line.
        self.line.forget_preempted(job_id);
        // A build still waiting sees it at once and leaves the line.
        self.line.changed();
        true
    }

    /// The Studio pictures the server prepares or renders, and the ones
    /// that wait, for the job line.
    pub fn studio_rows(&self) -> Vec<studio_render::StudioRow> {
        self.studio_renders.rows()
    }

    /// The splits of one-shot-color stacks that run now, for the job line.
    pub fn osc_splits_under_way(&self) -> Vec<osc_bands::OscSplitStatus> {
        self.osc_splits.under_way()
    }

    /// Every queued or running stack build, oldest first. Jobs outlive the
    /// page that started them, so a client that navigated away can still see
    /// the work and re-attach to it.
    /// A build the automatic refresh started becomes the user's: it keeps
    /// running, and no interruption stops it.
    pub fn adopt(&self, job_id: &str) {
        if let Some(job) = self.jobs.lock().unwrap().get_mut(job_id) {
            job.automatic = false;
        }
        if let Some(job) = self.color_jobs.lock().unwrap().get_mut(job_id) {
            job.automatic = false;
        }
        self.adopt_processing(job_id);
        // It runs as the person's: ahead of automatic work, and not stopped
        // for another person's work as automatic work is.
        self.line.set_tier(job_id, Tier::Person);
        // A restart brings it back as the person's too.
        self.line
            .update_journal(job_id, |origin: &mut journal::JournaledStackJob| {
                origin.set_automatic(false)
            });
    }

    /// Whether a build is the automatic refresh's, read now: a person can
    /// adopt it while it waits or runs, and it then takes their share.
    pub(crate) fn is_automatic(&self, job_id: &str) -> bool {
        self.jobs
            .lock()
            .unwrap()
            .get(job_id)
            .map(|job| job.automatic)
            .or_else(|| {
                self.color_jobs
                    .lock()
                    .unwrap()
                    .get(job_id)
                    .map(|job| job.automatic)
            })
            .unwrap_or(false)
    }

    /// Stop the server's re-applies, queued or running, in one project, so
    /// a refresh's builds of that project get the worker. Each waits for its
    /// turn again rather than ending.
    pub(crate) fn yield_automatic_processing(
        &self,
        database_id: &DatabaseId,
        project_id: ProjectId,
    ) {
        for run_id in self.automatic_processing_ids(database_id, project_id) {
            self.yielded.lock().unwrap().insert(run_id.clone());
            self.request_cancel(&run_id);
        }
    }

    /// Whether a run was stopped to make way for other work, rather than
    /// for good. Asking forgets it.
    pub(crate) fn take_yielded(&self, run_id: &str) -> bool {
        self.yielded.lock().unwrap().remove(run_id)
    }

    pub fn active(&self) -> Vec<StackActivityEntry> {
        let mut active: Vec<StackActivityEntry> = {
            let jobs = self.jobs.lock().unwrap();
            jobs.values()
                .filter(|job| {
                    matches!(
                        job.state,
                        StackJobState::Preparing | StackJobState::Queued | StackJobState::Running
                    )
                })
                .map(mono_activity)
                .collect()
        };
        {
            let color_jobs = self.color_jobs.lock().unwrap();
            active.extend(
                color_jobs
                    .values()
                    .filter(|job| {
                        matches!(
                            job.state,
                            StackJobState::Preparing
                                | StackJobState::Queued
                                | StackJobState::Running
                        )
                    })
                    .map(color_activity),
            );
        }
        active.extend(self.processing_activity());
        for entry in &mut active {
            entry.queue_position = self.line_position(&entry.job_id);
        }
        // Running work first, then the line in the order it will run, then
        // anything between the two, oldest first.
        active.sort_by(|left, right| {
            let rank = |entry: &StackActivityEntry| match (entry.state, entry.queue_position) {
                (StackJobState::Running, _) => (0, 0),
                (_, Some(position)) => (1, position),
                _ => (2, 0),
            };
            rank(left)
                .cmp(&rank(right))
                .then_with(|| left.created_unix_seconds.cmp(&right.created_unix_seconds))
                .then_with(|| left.job_id.cmp(&right.job_id))
        });
        active
    }

    /// Everything on disk that is still referenced: jobs a panel may poll,
    /// and jobs a durable latest index still names. Reads every project's
    /// index because a stack root hosts every project of a database. Fails
    /// with the index it could not read: without it, everything that index
    /// names would look unreferenced.
    fn cache_keep_set(&self, stack_root: &FsPath) -> Result<janitor::KeepSet, PathBuf> {
        use psf_stacking::hosted::{stack_folder, stack_kind, stacks};
        let mut mono_job_ids: std::collections::HashSet<String> =
            self.jobs.lock().unwrap().keys().cloned().collect();
        let mut color_job_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut color_input_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        // A color build's channel deconvolutions sit in the cache the channel
        // cards use; the build keeps them as a selection would.
        let mut color_deconvolution_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for job in self.color_jobs.lock().unwrap().values() {
            color_job_ids.insert(job.job_id.clone());
            if let Some(input_id) = &job.linear_input_id {
                color_input_ids.insert(input_id.clone());
            }
            color_deconvolution_ids.extend(job.input_deconvolution_ids.values().cloned());
        }
        let stacks = stacks(stack_root);
        for latest in try_read_indices::<LatestStackPreviews>(&stacks, "latest-project-")?
            .into_iter()
            .chain(try_read_indices::<LatestStackPreviews>(
                &stacks,
                "wbpp-project-",
            )?)
            // The channels split from one-shot-color stacks are stacks in
            // the same store.
            .chain(try_read_indices::<LatestStackPreviews>(
                &stacks,
                "osc-project-",
            )?)
        {
            for group in latest.groups {
                mono_job_ids.insert(group.job_id);
            }
        }
        for latest in try_read_indices::<color::LatestStackColorPreviews>(
            &stack_folder(stack_root, stack_kind::COLOR),
            "latest-project-",
        )? {
            for job in latest.jobs {
                color_job_ids.insert(job.job_id);
                if let Some(input_id) = job.linear_input_id {
                    color_input_ids.insert(input_id);
                }
                color_deconvolution_ids.extend(job.input_deconvolution_ids.into_values());
            }
        }
        let (stretch_ids, mut deconvolution_ids) = stretch::kept_processing(stack_root)?;
        deconvolution_ids.extend(color_deconvolution_ids);
        let mut artifact_search_ids: std::collections::HashSet<String> =
            self.artifact_jobs.lock().unwrap().keys().cloned().collect();
        artifact_search_ids.extend(artifact::kept_searches(
            stack_root,
            &mono_job_ids,
            &color_job_ids,
        ));
        Ok(janitor::KeepSet {
            mono_job_ids,
            color_job_ids,
            color_input_ids,
            stretch_ids,
            deconvolution_ids,
            artifact_search_ids,
        })
    }

    /// Sweep superseded artifacts after a build settles, and each hour.
    /// Failures are logged; pruning never fails a build.
    pub(crate) fn prune_cache(&self, stack_root: &FsPath) {
        let keep = match self.cache_keep_set(stack_root) {
            Ok(keep) => keep,
            Err(unreadable) => {
                tracing::warn!(
                    "Not pruning stacks below {}: {} could not be read, so it is unclear \
                     which stacks are still in use",
                    stack_root.display(),
                    unreadable.display()
                );
                return;
            }
        };
        janitor::prune(stack_root, &keep, SEIZA_STACKING_OUTPUT_VERSION);
        let active_sources = self
            .jobs
            .lock()
            .unwrap()
            .values()
            .map(|job| (job.job_id.clone(), job.artifact_revision.clone()))
            .collect();
        rc_astro::prune_rc_astro_cache(stack_root, &active_sources);
    }

    /// The stack worker, when nothing holds it: work that removes files a
    /// build may read takes it so none runs meanwhile.
    pub fn try_maintenance_permit(&self) -> Option<Lease> {
        self.line.try_reserve_main()
    }

    /// [`Self::try_maintenance_permit`], waiting for the worker to come free.
    /// Artifact searches waiting in the line or running, each with its
    /// place in line while it waits.
    pub fn artifact_searches_under_way(&self) -> Vec<(artifact::ArtifactSearchJob, Option<usize>)> {
        let searches: Vec<_> = self
            .artifact_jobs
            .lock()
            .unwrap()
            .values()
            .filter(|job| {
                matches!(
                    job.state,
                    artifact::ArtifactSearchState::Queued | artifact::ArtifactSearchState::Running
                )
            })
            .cloned()
            .collect();
        searches
            .into_iter()
            .map(|job| {
                let position = (job.state == artifact::ArtifactSearchState::Queued)
                    .then(|| self.line_position(&job.search_id))
                    .flatten();
                (job, position)
            })
            .collect()
    }

    pub async fn acquire_maintenance_permit(&self) -> Result<Lease, String> {
        Ok(self.line.reserve_main().await)
    }

    fn insert(&self, job: StackPreviewJob) -> bool {
        let mut jobs = self.jobs.lock().unwrap();
        if jobs.len() >= MAX_REMEMBERED_JOBS && !jobs.contains_key(&job.job_id) {
            let Some(oldest) = jobs
                .values()
                .filter(|entry| {
                    matches!(
                        entry.state,
                        StackJobState::Completed
                            | StackJobState::Failed
                            | StackJobState::Cancelled
                            | StackJobState::Replaced
                    )
                })
                .min_by_key(|entry| entry.created_unix_seconds)
                .map(|entry| entry.job_id.clone())
            else {
                if matches!(job.state, StackJobState::Queued | StackJobState::Preparing)
                    && jobs.len() < MAX_QUEUED_JOBS
                {
                    jobs.insert(job.job_id.clone(), job);
                    return true;
                }
                return false;
            };
            jobs.remove(&oldest);
        }
        jobs.insert(job.job_id.clone(), job);
        true
    }

    /// Whether another queued or running build still has channels of this
    /// target to stack, so color for it should wait for that build.
    fn target_still_building(
        &self,
        database_id: &DatabaseId,
        project_id: ProjectId,
        target_id: StackTarget,
        finished_job: &str,
    ) -> bool {
        self.jobs.lock().unwrap().values().any(|job| {
            job.job_id != finished_job
                && job.database_id == *database_id
                && job.project_id == project_id
                && matches!(job.state, StackJobState::Queued | StackJobState::Running)
                && job.groups.iter().any(|group| {
                    group.target_id == target_id
                        && matches!(
                            group.state,
                            StackGroupState::Queued | StackGroupState::Running
                        )
                })
        })
    }

    fn update(&self, job_id: &str, update: impl FnOnce(&mut StackPreviewJob)) {
        if let Some(job) = self.jobs.lock().unwrap().get_mut(job_id) {
            update(job);
        }
    }

    /// Queue a preview render on a finished build, if it is still finished:
    /// the check and the change happen under one lock, so two Builds that
    /// find the build at once queue one render. A build no longer in memory
    /// is put back first. False when the build is queued or running, or
    /// there is no room for it. A person's Build makes the job theirs; an
    /// automatic one leaves a person's job theirs.
    fn begin_preview_render(
        &self,
        finished: &StackPreviewJob,
        stale: &[usize],
        automatic: bool,
        color_defaults: Option<color::StackColorProcessing>,
    ) -> bool {
        if self.get(&finished.job_id).is_none() && !self.insert(finished.clone()) {
            return false;
        }
        let mut jobs = self.jobs.lock().unwrap();
        let Some(job) = jobs.get_mut(&finished.job_id) else {
            return false;
        };
        if job.state != StackJobState::Completed {
            return false;
        }
        job.state = StackJobState::Queued;
        job.automatic &= automatic;
        if color_defaults.is_some() {
            job.color_defaults = color_defaults;
        }
        for &index in stale {
            if let Some(group) = job.groups.get_mut(index) {
                group.phase = PHASE_RENDER_QUEUED.into();
            }
        }
        true
    }

    /// Point the cards at a finished build's channels.
    fn persist_latest(
        &self,
        ctx: &dyn StackCatalog,
        job: &StackPreviewJob,
    ) -> Result<CardChanges, String> {
        let mosaic = job
            .groups
            .iter()
            .any(|group| group.target_id == StackTarget::mosaic(job.project_id));
        let current = ctx
            .catalog()
            .read_blocking(|conn| ctx.exposure_groups(conn, job.project_id, mosaic))
            .map_err(|error| format!("Failed to load project exposure groups: {error:?}"))?;
        let _guard = self.latest_write.lock().unwrap();
        persist_latest_groups_with_exposures(
            ctx.catalog().stack_root.as_path(),
            job,
            Some(&current),
        )
    }
}

#[cfg(test)]
impl<S: StackHost> StackPreviewManager<S> {
    /// Put a build that does nothing in line under `job_id`, stopped by its
    /// own flag.
    pub(crate) fn queue_test_build(&self, job_id: &str) {
        let known = self.line.stop_flag(job_id);
        let stop = known.unwrap_or_else(|| self.track_job(job_id));
        assert!(self
            .line
            .submit(
                psf_guard_core::job_line::testing::entry(job_id, Lane::Main, stop),
                None
            )
            .is_ok());
    }

    /// Dispatch the main lane once, as its dispatcher would: the entry
    /// that runs, or one settled because it was stopped while it waited.
    /// The lane is free again as soon as this returns.
    pub(crate) async fn dispatch_next(&self) -> (bool, String) {
        use psf_guard_core::job_line::Dispatch;
        match self.line.next(Lane::Main).await {
            Dispatch::Run { id, .. } => (true, id),
            Dispatch::Stopped { id, .. } => (false, id),
        }
    }
}

impl<S: StackHost> Default for StackPreviewManager<S> {
    fn default() -> Self {
        Self::new()
    }
}

/// Exposure length in seconds from an acquired-image record, or zero when the
/// record does not say.
///
/// N.I.N.A. and PSF Guard's own importer spell this differently, and a value
/// can arrive as a number or as text, so take the first that reads as a finite
/// positive number.
fn exposure_seconds_from_metadata(metadata_json: &str) -> f64 {
    psf_guard_core::exposure_groups::exposure_seconds_from_metadata(metadata_json).unwrap_or(0.0)
}

#[derive(Serialize, Deserialize)]
struct PreparedJob {
    public: StackPreviewJob,
    groups: Vec<PreparedGroup>,
    /// Reference frames of channels queued beside this one, stacked in jobs
    /// of their own. They only teach the pier-side mapping, so a channel
    /// that was never solved still faces the way its solved siblings do.
    orientation_peers: Vec<PreparedFrame>,
    stack_root: PathBuf,
    calibration_root: PathBuf,
    north_up: bool,
    order: snr::StackFrameOrder,
}

/// Whether a solved frame already faces north-ish up.
///
/// `CD` maps a pixel offset to a world offset, so its second row is the
/// gradient of declination across the frame — the direction north points in
/// pixel space. Seiza's unrotated, unflipped WCS puts north toward decreasing
/// Y, so a negative Y component means the frame is already the right way up.
///
/// A frame whose north runs along a row has no meaningful Y component, and
/// solve noise either side of zero would split two channels that should agree.
/// Those fall back to the X component, which is far from zero exactly when the
/// Y one is not.
///
/// Returns `None` for a matrix that cannot describe a sky rotation at all, so
/// a broken solve falls through to the next anchor rather than being trusted
/// over it.
fn faces_north_up(cd: [[f64; 2]; 2]) -> Option<bool> {
    let determinant = cd[0][0].mul_add(cd[1][1], -cd[0][1] * cd[1][0]);
    if !determinant.is_finite() || determinant == 0.0 {
        return None;
    }
    let north_x = cd[1][0];
    let north_y = cd[1][1];
    if !north_x.is_finite() || !north_y.is_finite() {
        return None;
    }
    if north_y.abs() > north_x.abs() * 1.0e-6 {
        return Some(north_y < 0.0);
    }
    Some(north_x > 0.0)
}

/// Whether a frame sits west of the pier. `None` when the mount recorded
/// nothing usable.
fn is_west_of_pier(pier_side: &str) -> Option<bool> {
    let side = pier_side.trim().to_ascii_lowercase();
    let side = side.strip_prefix("pier").unwrap_or(&side).trim_start();
    match side.chars().next()? {
        'w' => Some(true),
        'e' => Some(false),
        _ => None,
    }
}

/// The reference frame's pier side, as N.I.N.A. and friends record it.
fn pier_side_from_headers(headers: &[(String, seiza_fits::HeaderValue)]) -> Option<&str> {
    headers.iter().find_map(|(key, value)| {
        if !key.eq_ignore_ascii_case("PIERSIDE") {
            return None;
        }
        match value {
            seiza_fits::HeaderValue::String(text) => Some(text.as_str()),
            _ => None,
        }
    })
}

/// What one group's reference frame says about which way up it is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct ReferenceOrientation {
    /// Whether its own solved or embedded sky rotation puts north in the upper
    /// half of the frame.
    north_up: Option<bool>,
    /// Whether it sits west of the pier.
    west_of_pier: Option<bool>,
}

/// Whether a frame west of the pier faces north up on this rig, learned from
/// every reference frame in the job that reported both.
///
/// Pier side on its own says nothing about where north is, so canonicalising on
/// it is an arbitrary choice — and an arbitrary choice does not have to match
/// what a solved sibling channel decided. One solved frame anywhere in the job
/// settles it for the unsolved ones, which is what keeps the channels of a
/// target facing the same way.
///
/// Disagreeing frames are counted rather than trusted in order, so a single bad
/// solve cannot invert every unsolved channel. A tie teaches nothing.
fn calibrate_pier_side(orientations: &[ReferenceOrientation]) -> Option<bool> {
    let (mut west_up, mut west_down) = (0usize, 0usize);
    for orientation in orientations {
        let (Some(north_up), Some(west)) = (orientation.north_up, orientation.west_of_pier) else {
            continue;
        };
        if north_up == west {
            west_up += 1;
        } else {
            west_down += 1;
        }
    }
    match west_up.cmp(&west_down) {
        std::cmp::Ordering::Greater => Some(true),
        std::cmp::Ordering::Less => Some(false),
        std::cmp::Ordering::Equal => None,
    }
}

/// Which way up one reference frame faces, and what settled it.
///
/// Its own sky rotation wins. Failing that, its pier side read through the
/// job's calibration — or, when nothing in the job was solved, through an
/// arbitrary but shared assumption, which still leaves every channel agreeing
/// with the others.
fn anchored_north_up(
    orientation: ReferenceOrientation,
    pier_calibration: Option<bool>,
) -> Option<(bool, &'static str)> {
    if let Some(north_up) = orientation.north_up {
        return Some((north_up, orientation_source::SKY_ANCHOR));
    }
    let west = orientation.west_of_pier?;
    let west_is_north_up = pier_calibration.unwrap_or(true);
    Some((west == west_is_north_up, orientation_source::PIER_SIDE))
}

/// How a channel's phase starts while its telescopes' stacks are solved,
/// placed and fused; the rest is what is being done.
const PHASE_FUSING: &str = "Fusing:";

/// A finished channel waiting for its card preview to be rendered again. The
/// channel stays Ready throughout: its stack is finished, so its processing,
/// FITS and searches stay available.
const PHASE_RENDER_QUEUED: &str = "render-queued";
/// A finished channel whose card preview is being rendered again.
const PHASE_RENDERING: &str = "rendering";

/// Whether a channel is still in a job's work: building, or a finished
/// channel whose preview is being rendered again.
fn group_in_flight(group: &StackGroupStatus) -> bool {
    match group.state {
        StackGroupState::Queued | StackGroupState::Running => true,
        StackGroupState::Ready => {
            group.phase == PHASE_RENDER_QUEUED || group.phase == PHASE_RENDERING
        }
        _ => false,
    }
}

/// Point the cards at a finished build, and carry the processing each card
/// showed to the new stack it shows. `personal` when a person asked for the
/// build, so the processing is theirs to run next. When the project's stacks
/// are others than before, [`StackUpkeep::stacks_changed`] is called.
pub(crate) fn persist_latest_and_reapply<S: StackHost>(
    state: &Arc<S>,
    ctx: &dyn StackCatalog,
    job: &StackPreviewJob,
    personal: bool,
) -> Result<(), String> {
    // A page that reads the project's channels meanwhile is told a split is
    // under way, and reads again until this ends.
    let publishing = state
        .stack_previews()
        .osc_splits
        .begin_publishing(&ctx.catalog().id, job.project_id);
    let CardChanges {
        moved,
        first,
        other_stacks,
    } = state.stack_previews().persist_latest(ctx, job)?;
    // Before the split, which can take seconds: a page that reads the new
    // card must find the default View setup it waits for.
    reapply::after_first_build(state, ctx, job.project_id, first, personal);
    // A one-shot-color stack's channels follow its cards: this splits a
    // stack the build just made, as the build's last step, and does nothing
    // for a project with no such stack.
    let published = osc_bands::publish(ctx, job.project_id);
    drop(publishing);
    for failure in &published.failed {
        tracing::warn!(
            project_id = %job.project_id,
            "Could not split a one-shot-color stack into channels: {failure}"
        );
    }
    if !moved.is_empty() {
        reapply::after_build(state, ctx, job.project_id, moved, personal);
    }
    if other_stacks {
        state.stacks_changed(&ctx.catalog().id, job.project_id);
    }
    Ok(())
}

/// A person's work takes the stacking worker: the automatic entry running
/// on it, if any, stops at its checkpoint and goes back in the line behind
/// the person's work. A stopped re-apply waits for its turn again.
/// Automatic work still waiting stays in line, behind the person's.
pub(crate) fn interrupt_automatic<S: StackHost>(state: &S) {
    state.stack_previews().line.preempt_automatic(Lane::Main);
}

/// Ask a queued or running stack build to stop. Returns the job as it stands;
/// the worker settles it into `cancelled` within a frame's work. A job that
/// already finished is refused rather than silently accepted, so the UI can
/// tell "stopped" from "too late".
pub async fn cancel_stack_preview_job<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteStacks,
    Path((_db_id, project_id, job_id)): Path<(DatabaseId, ProjectId, String)>,
) -> Result<Json<ApiResponse<StackPreviewJob>>, AppError> {
    validate_job_id(&job_id)?;
    let job = state
        .stack_previews()
        .get(&job_id)
        .ok_or(AppError::NotFound)?;
    if job.database_id != ctx.catalog().id.as_str() || job.project_id != project_id {
        return Err(AppError::NotFound);
    }
    if !state.stack_previews().request_cancel(&job_id) {
        return Err(AppError::BadRequest(
            "This stack build has already finished".into(),
        ));
    }
    Ok(Json(ApiResponse::success(
        state
            .stack_previews()
            .get(&job_id)
            .unwrap_or(job)
            .for_client(),
    )))
}

/// `GET /api/db/{db}/projects/{project}/stack-previews/wbpp` — the stacks
/// WBPP made for this project and PSF Guard took in.
pub async fn get_wbpp_stacks(
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
) -> Json<ApiResponse<LatestStackPreviews>> {
    Json(ApiResponse::success(wbpp_stacks::load_index(
        &ctx, project_id,
    )))
}

/// `GET /api/db/{db}/projects/{project}/stack-previews/wbpp/{job}/log` —
/// the WBPP log stored with one of this project's WBPP stacks.
pub async fn download_wbpp_stack_log(
    ctx: RouteCatalog,
    Path((_db_id, project_id, job_id)): Path<(DatabaseId, ProjectId, String)>,
) -> Result<Response, AppError> {
    let index = wbpp_stacks::load_index(&ctx, project_id);
    let source = index
        .groups
        .iter()
        .find(|entry| entry.job_id == job_id)
        .and_then(|entry| entry.wbpp.as_ref())
        .ok_or(AppError::NotFound)?;
    let name = source
        .log_name
        .as_deref()
        .ok_or_else(|| AppError::NotFoundMessage("This WBPP stack has no log.".into()))?
        .replace(['"', '\\', '/'], "");
    validate_job_id(&job_id)?;
    let path = wbpp_stacks::stored_log_path(ctx.catalog().stack_root.as_path(), &job_id);
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| AppError::NotFoundMessage("The stored WBPP log is missing.".into()))?;
    let length = file
        .metadata()
        .await
        .map_err(|error| AppError::InternalError(format!("Failed to stat WBPP log: {error}")))?
        .len();
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(CONTENT_LENGTH, length)
        .header(
            CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}\""),
        )
        .header(CACHE_CONTROL, "private, no-cache")
        .body(file_body(file))
        .map_err(|error| AppError::InternalError(format!("Failed to build log response: {error}")))
}

/// `GET /api/db/{db}/projects/{project}/stack-previews/osc` — the project's
/// one-shot-color filters, what each one's stacks are split into, the split
/// of each that waits, runs or failed, and the channel stacks that are
/// channel sources now.
pub async fn get_osc_channels<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
) -> Result<Json<ApiResponse<osc_bands::OscChannels>>, AppError> {
    let stacks = project_cards(&ctx, project_id)?;
    Ok(Json(ApiResponse::success(osc_bands::view_with(
        &ctx,
        project_id,
        &stacks,
        &state.stack_previews().osc_splits,
    ))))
}

/// The project's cards that are current, or none when it has no index.
fn project_cards(
    ctx: &dyn StackCatalog,
    project_id: ProjectId,
) -> Result<Vec<LatestStackPreviewGroup>, AppError> {
    let Ok(bytes) = std::fs::read(latest_path(ctx.catalog().stack_root.as_path(), project_id))
    else {
        return Ok(Vec::new());
    };
    let latest = serde_json::from_slice::<LatestStackPreviews>(&bytes).map_err(|error| {
        AppError::InternalError(format!("Invalid latest stack preview index: {error}"))
    })?;
    if latest.database_id != ctx.catalog().id.as_str() || latest.project_id != project_id {
        return Ok(Vec::new());
    }
    Ok(current_project_latest_stacks(ctx, project_id, latest)?.groups)
}

#[derive(Debug, Deserialize)]
pub struct SetOscModeRequest {
    /// The filter, as the frames' FILTER header spells it.
    pub filter_name: String,
    pub mode: psf_studio_core::osc::OscMode,
    /// The camera's red, green and blue response to each of the mode's
    /// lines, for a sensor other than an IMX571. Omitted uses the built-in
    /// responses.
    #[serde(default)]
    pub responses: Option<Vec<seiza_compose::LineResponse>>,
}

/// `PUT /api/db/{db}/projects/{project}/stack-previews/osc/modes` — choose
/// what one filter's one-shot-color stacks are split into.
///
/// The request saves the mode, queues the split of that filter's stacks as
/// a job and answers `202` at once with the project's view: the saved mode,
/// and the filter's `split`, which the page follows on the `osc` route.
/// The split reads and writes FITS files, so it never runs here; see
/// [`osc_bands::OscSplits`]. A second request for the same filter joins the
/// split that waits, or queues one more behind the split that runs.
pub async fn set_osc_mode<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
    Json(request): Json<SetOscModeRequest>,
) -> Result<(StatusCode, Json<ApiResponse<osc_bands::OscChannels>>), AppError> {
    let filter_name = request.filter_name.trim().to_string();
    if filter_name.is_empty() {
        return Err(AppError::BadRequest("Enter the filter's name.".into()));
    }
    let split = psf_studio_core::osc::OscSplit {
        mode: request.mode,
        responses: request.responses,
    };
    let ctx = Arc::clone(&ctx.stack_catalog());
    // Two small index files are read and one is written.
    let view = tokio::task::spawn_blocking(move || {
        osc_bands::save_mode(&ctx, project_id, &filter_name, split)
            .map_err(AppError::BadRequest)?;
        let splits = &state.stack_previews().osc_splits;
        splits.start(&state, &ctx, project_id, &filter_name);
        let stacks = project_cards(&ctx, project_id)?;
        Ok::<_, AppError>(osc_bands::view_with(&ctx, project_id, &stacks, splits))
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok((StatusCode::ACCEPTED, Json(ApiResponse::success(view))))
}

pub async fn get_latest_stack_previews<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteStacks,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
) -> Result<Json<ApiResponse<LatestStackPreviews>>, AppError> {
    let path = latest_path(ctx.catalog().stack_root.as_path(), project_id);
    let latest = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<LatestStackPreviews>(&bytes).map_err(|error| {
            AppError::InternalError(format!("Invalid latest stack preview index: {error}"))
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => LatestStackPreviews {
            schema_version: 1,
            database_id: ctx.catalog().id.clone(),
            project_id,
            updated_unix_seconds: 0,
            groups: Vec::new(),
        },
        Err(error) => {
            return Err(AppError::InternalError(format!(
                "Failed to read latest stack preview index: {error}"
            )))
        }
    };
    if latest.database_id != ctx.catalog().id.as_str() || latest.project_id != project_id {
        return Err(AppError::NotFound);
    }
    let catalog = ctx.stack_catalog();
    let latest = tokio::task::spawn_blocking(move || {
        let latest = current_project_latest_stacks(&*catalog, project_id, latest)?;
        let mut latest = latest.for_client();
        // A one-shot-color stack's calibrated preview goes out of date with a
        // new solve or Gaia catalog; a mono stack's never does.
        for entry in &mut latest.groups {
            entry.default_setup = stretch::default_setup_status(
                state.stack_previews(),
                catalog.catalog().stack_root.as_path(),
                &stretch::mono_source_key(&entry.job_id, entry.group.index),
                &entry.artifact_revision,
            );
            let group = &mut entry.group;
            group.color_calibration_outdated = preview_calibration_outdated(group, || {
                osc_calibration_source(
                    state.as_ref(),
                    &*catalog,
                    group.reference_image_id,
                    group.sky_orientation.clone(),
                    &fits_path(
                        catalog.catalog().stack_root.as_path(),
                        &entry.job_id,
                        group.index,
                    ),
                )
            });
        }
        Ok::<_, AppError>(latest)
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(latest)))
}

pub async fn get_stack_preview_job<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteStacks,
    Path((_db_id, project_id, job_id)): Path<(DatabaseId, ProjectId, String)>,
) -> Result<Json<ApiResponse<StackPreviewJob>>, AppError> {
    validate_job_id(&job_id)?;
    if let Some(job) = state.stack_previews().get(&job_id) {
        if job.database_id != ctx.catalog().id.as_str() || job.project_id != project_id {
            return Err(AppError::NotFound);
        }
        return Ok(Json(ApiResponse::success(job.for_client())));
    }
    let path = manifest_path(ctx.catalog().stack_root.as_path(), &job_id);
    let bytes = std::fs::read(path).map_err(|_| AppError::NotFound)?;
    let job: StackPreviewJob = serde_json::from_slice(&bytes)
        .map_err(|error| AppError::InternalError(format!("Invalid stack manifest: {error}")))?;
    if job.database_id != ctx.catalog().id.as_str() || job.project_id != project_id {
        return Err(AppError::NotFound);
    }
    let _ = state.stack_previews().insert(job.clone());
    Ok(Json(ApiResponse::success(job.for_client())))
}

pub async fn get_stack_preview_image(
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
    Query(query): Query<StackPreviewImageQuery>,
) -> Result<Response, AppError> {
    validate_job_id(&job_id)?;
    let path = if query.live {
        live::path(ctx.catalog().stack_root.as_path(), &job_id, group_index)
    } else {
        match query.size {
            StackPreviewImageSize::Screen => {
                preview_path(ctx.catalog().stack_root.as_path(), &job_id, group_index)
            }
            StackPreviewImageSize::Original => {
                original_preview_path(ctx.catalog().stack_root.as_path(), &job_id, group_index)
            }
        }
    };
    stack_png_response(&path, query.live).await
}

/// Sends the picture of a stack. A finished stack's never changes, so a
/// browser keeps it unless `live`.
pub async fn stack_png_response(path: &FsPath, live: bool) -> Result<Response, AppError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let length = file
        .metadata()
        .await
        .map_err(|error| AppError::InternalError(format!("Failed to stat stack PNG: {error}")))?
        .len();
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "image/png")
        .header(CONTENT_LENGTH, length)
        .header(
            CACHE_CONTROL,
            if live {
                "private, no-store"
            } else {
                "private, max-age=31536000, immutable"
            },
        )
        .body(file_body(file))
        .map_err(|error| {
            AppError::InternalError(format!("Failed to build stack PNG response: {error}"))
        })
}

/// A group's progressive signal-to-noise curve, including interpretation
/// corrections for mosaics whose sidecars predate coverage-aware reporting.
pub async fn get_stack_preview_snr(
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
) -> Result<Response, AppError> {
    validate_job_id(&job_id)?;
    let path = snr_path(ctx.catalog().stack_root.as_path(), &job_id, group_index);
    let body = tokio::fs::read(&path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let mut curve: snr::ProgressiveSnr = serde_json::from_slice(&body)
        .map_err(|error| AppError::InternalError(format!("Invalid stack SNR curve: {error}")))?;
    if !curve.mosaic
        && let Ok(bytes) =
            tokio::fs::read(manifest_path(ctx.catalog().stack_root.as_path(), &job_id)).await
        && let Ok(job) = serde_json::from_slice::<StackPreviewJob>(&bytes)
        && job
            .groups
            .get(group_index)
            .is_some_and(|group| group.target_id.is_mosaic())
    {
        curve = snr::ProgressiveSnr::for_mosaic(curve.order, curve.points);
    }
    let body = serde_json::to_vec_pretty(&curve).map_err(|error| {
        AppError::InternalError(format!("Failed to encode stack SNR curve: {error}"))
    })?;
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "application/json")
        .header(CONTENT_LENGTH, body.len())
        .header(CACHE_CONTROL, "private, no-cache")
        .body(Body::from(body))
        .map_err(|error| {
            AppError::InternalError(format!("Failed to build stack SNR response: {error}"))
        })
}

pub async fn download_stack_preview_fits(
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
) -> Result<Response, AppError> {
    validate_job_id(&job_id)?;
    let path = fits_path(ctx.catalog().stack_root.as_path(), &job_id, group_index);
    let filename = format!("psf-guard-stack-{}-{group_index}.fits", &job_id[..12]);
    stack_fits_response(&path, &filename).await
}

/// GET …/stack-previews/{job}/{group}/telescopes/{telescope}/fits: the
/// stack of one telescope's lights, before it was fused with the others.
pub async fn download_telescope_stack_fits(
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index, telescope)): Path<(DatabaseId, String, usize, usize)>,
) -> Result<Response, AppError> {
    validate_job_id(&job_id)?;
    let path = fused_channel::telescope_fits_path(
        ctx.catalog().stack_root.as_path(),
        &job_id,
        group_index,
        telescope,
    );
    let filename = format!(
        "psf-guard-stack-{}-{group_index}-telescope-{}.fits",
        &job_id[..12],
        telescope + 1
    );
    stack_fits_response(&path, &filename).await
}

/// Sends a stack's FITS file as a download called `filename`, which a
/// browser may keep: a rebuilt stack has another address.
pub async fn stack_fits_response(path: &FsPath, filename: &str) -> Result<Response, AppError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let length = file
        .metadata()
        .await
        .map_err(|error| AppError::InternalError(format!("Failed to stat stack FITS: {error}")))?
        .len();
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "application/fits")
        .header(CONTENT_LENGTH, length)
        .header(
            CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .header(CACHE_CONTROL, "private, max-age=31536000, immutable")
        .body(file_body(file))
        .map_err(|error| {
            AppError::InternalError(format!("Failed to build stack FITS response: {error}"))
        })
}

/// GET …/stack-previews/{job}/{group}/clipped: where the stack's frames
/// clipped, as the stacker recorded it, for continuum subtraction in
/// PSF-Studio. Not found when the stacker kept no map.
pub async fn download_stack_preview_clipped(
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
) -> Result<Response, AppError> {
    validate_job_id(&job_id)?;
    let path = clipped_path(ctx.catalog().stack_root.as_path(), &job_id, group_index);
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let length = file
        .metadata()
        .await
        .map_err(|error| AppError::InternalError(format!("Failed to stat clipped map: {error}")))?
        .len();
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "application/fits")
        .header(CONTENT_LENGTH, length)
        .header(CACHE_CONTROL, "private, no-cache")
        .body(file_body(file))
        .map_err(|error| {
            AppError::InternalError(format!("Failed to build clipped map response: {error}"))
        })
}

/// A stack's coverage and rejection maps, or none when the stack was built
/// before PSF Guard kept them.
#[derive(Debug, Serialize)]
pub struct StackMapsResponse {
    pub maps: Option<StackMaps>,
}

/// GET …/stack-previews/{job}/{group}/maps: how many frames reached each
/// part of the stack, and how many samples the stack left out there.
pub async fn get_stack_preview_maps(
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
) -> Result<Json<ApiResponse<StackMapsResponse>>, AppError> {
    validate_job_id(&job_id)?;
    if !fits_path(ctx.catalog().stack_root.as_path(), &job_id, group_index).is_file() {
        return Err(AppError::NotFound);
    }
    let path = stack_maps_path(ctx.catalog().stack_root.as_path(), &job_id, group_index);
    let maps = tokio::task::spawn_blocking(move || read_stack_maps(&path))
        .await
        .map_err(|error| AppError::InternalError(error.to_string()))?
        .map_err(AppError::InternalError)?;
    Ok(Json(ApiResponse::success(StackMapsResponse { maps })))
}

/// GET …/stack-previews/{job}/{group}/fits/window: a rectangle of the stack
/// FITS, for the inspector's pointer readout.
pub async fn read_stack_preview_window(
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
    Query(window): Query<psf_guard_core::pixel_window::WindowQuery>,
) -> Result<Json<ApiResponse<psf_guard_core::pixel_window::PixelWindowResponse>>, AppError> {
    validate_job_id(&job_id)?;
    psf_guard_core::pixel_window::read(
        fits_path(ctx.catalog().stack_root.as_path(), &job_id, group_index),
        window,
    )
    .await
}

/// GET …/stack-previews/{job}/{group}/solution: the plate solution of the
/// stack's grid, for the inspector's RA/Dec and sky overlay, or null when no
/// integrated frame is solved.
pub async fn get_stack_preview_solution<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
) -> Result<Json<ApiResponse<Option<crate::sky::StackSolution>>>, AppError> {
    let context = Arc::clone(&ctx.stack_catalog());
    let solution = tokio::task::spawn_blocking(move || {
        let job = stack_job(&state, &context, &job_id)?;
        let group = job
            .groups
            .into_iter()
            .find(|group| group.index == group_index && group.state == StackGroupState::Ready)
            .ok_or(AppError::NotFound)?;
        Ok::<_, AppError>(crate::sky::mono_stack_solution(&context, &job_id, &group))
    })
    .await
    .map_err(|_| AppError::InternalError("The stack's plate solution lookup stopped".into()))??;
    Ok(Json(ApiResponse::success(solution)))
}

pub async fn apply_stack_preview_stretch<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
    Query(query): Query<StackProcessingSelectionQuery>,
    Json(request): Json<stretch::StackViewProcessingRequest>,
) -> Result<axum::response::Response, AppError> {
    let source = stack_processing_source(&state, &ctx, &job_id, group_index)?;
    validate_processing_revision(query.v.as_deref(), &source.revision)?;
    let result = stretch::apply_to_fits(
        Arc::clone(&state),
        ctx.catalog().id.clone(),
        ctx.catalog().stack_root.clone(),
        source,
        request,
        !query.poll,
    )
    .await?;
    Ok(stretch::apply_response(result, state.stack_previews()))
}

#[derive(Debug, Default, Deserialize)]
pub struct StackProcessingSelectionQuery {
    pub v: Option<String>,
    #[serde(default)]
    pub poll: bool,
}

pub async fn get_stack_preview_processing<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
    Query(query): Query<StackProcessingSelectionQuery>,
) -> Result<Json<ApiResponse<Option<stretch::StackStretchPreview>>>, AppError> {
    let source = stack_processing_source(&state, &ctx, &job_id, group_index)?;
    validate_processing_revision(query.v.as_deref(), &source.revision)?;
    let mut preview = stretch::selected_or_carried(
        state.stack_previews(),
        ctx.catalog().stack_root.as_path(),
        &source.key,
        &source.revision,
    )?;
    // A one-shot-color stack's processing goes out of date with a new solve
    // or Gaia catalog, as its build preview does.
    if let (Some(preview), Some(current)) = (preview.as_mut(), source.calibration.as_ref()) {
        preview.color_calibration_outdated = color_calibration::calibration_outdated(
            preview.color_calibration_basis.as_ref(),
            preview.color_calibration.as_ref(),
            current,
        )
        .map(|reason| format!("{reason}; apply the processing again"));
    }
    Ok(Json(ApiResponse::success(preview)))
}

pub async fn clear_stack_preview_processing<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteStacks,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
    Query(query): Query<StackProcessingSelectionQuery>,
) -> Result<StatusCode, AppError> {
    let source = stack_processing_source(&state, &ctx, &job_id, group_index)?;
    validate_processing_revision(query.v.as_deref(), &source.revision)?;
    // Reverting also stops processing the server was about to re-apply.
    reapply::replaced_by_person(&state, &source, None);
    stretch::clear_selected_processing(
        ctx.catalog().stack_root.as_path(),
        &source.key,
        &source.revision,
    )?;
    Ok(StatusCode::NO_CONTENT)
}

fn validate_processing_revision(expected: Option<&str>, actual: &str) -> Result<(), AppError> {
    if expected.is_some_and(|expected| expected != actual) {
        return Err(AppError::Conflict(
            "The stack was rebuilt; refresh its processing selection".into(),
        ));
    }
    Ok(())
}

/// Finished, catalog-owned artifacts; never resolve a caller-supplied path.
pub fn contribution_outputs(
    ctx: &dyn StackCatalog,
    project: ProjectId,
    target: StackTarget,
) -> Vec<(LatestStackPreviewGroup, PathBuf)> {
    let mut groups = std::fs::read(latest_path(ctx.catalog().stack_root.as_path(), project))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LatestStackPreviews>(&bytes).ok())
        .filter(|i| i.database_id == ctx.catalog().id.as_str() && i.project_id == project)
        .and_then(|i| current_project_latest_stacks(ctx, project, i).ok())
        .map(|i| i.groups)
        .unwrap_or_default();
    groups.extend(wbpp_stacks::load_index(ctx, project).groups);
    groups
        .into_iter()
        .filter(|g| g.group.target_id == target && g.group.state == StackGroupState::Ready)
        .filter_map(|mut g| {
            if validate_job_id(&g.job_id).is_err() {
                return None;
            }
            let path = fits_path(ctx.catalog().stack_root.as_path(), &g.job_id, g.group.index);
            g.group.strip_for_client();
            path.is_file().then_some((g, path))
        })
        .collect()
}

/// A stack job of this database: the live one while it runs, else its
/// manifest.
fn stack_job<S: StackHost>(
    state: &Arc<S>,
    ctx: &dyn StackCatalog,
    job_id: &str,
) -> Result<StackPreviewJob, AppError> {
    validate_job_id(job_id)?;
    let job = if let Some(job) = state.stack_previews().get(job_id) {
        job
    } else {
        let bytes = std::fs::read(manifest_path(ctx.catalog().stack_root.as_path(), job_id))
            .map_err(|_| AppError::NotFound)?;
        serde_json::from_slice::<StackPreviewJob>(&bytes).map_err(|error| {
            AppError::InternalError(format!("Invalid stack preview manifest: {error}"))
        })?
    };
    if job.database_id != ctx.catalog().id.as_str() {
        return Err(AppError::NotFound);
    }
    Ok(job)
}

fn stack_processing_source<S: StackHost>(
    state: &Arc<S>,
    ctx: &dyn StackCatalog,
    job_id: &str,
    group_index: usize,
) -> Result<stretch::StretchSource, AppError> {
    let job = stack_job(state, ctx, job_id)?;
    let group = job
        .groups
        .get(group_index)
        .filter(|group| group.index == group_index && group.state == StackGroupState::Ready)
        .ok_or(AppError::NotFound)?;
    Ok(stretch::StretchSource {
        key: stretch::mono_source_key(job_id, group.index),
        revision: job.artifact_revision,
        path: fits_path(ctx.catalog().stack_root.as_path(), job_id, group.index),
        scope: processing_queue::ProcessingScope {
            database_id: ctx.catalog().id.clone(),
            project_id: job.project_id,
            target_id: group.target_id,
            target_name: group.target_name.clone(),
            channel: group.filter_name.clone(),
            exposure: group
                .exposure_group
                .as_ref()
                .map(|exposure| exposure.label.clone()),
        },
        job_id: job_id.to_string(),
        group_index: group.index,
        calibration: (group.output_channels == 3).then(|| {
            osc_calibration_source(
                state.as_ref(),
                ctx,
                group.reference_image_id,
                group.sky_orientation.clone(),
                &fits_path(ctx.catalog().stack_root.as_path(), job_id, group.index),
            )
        }),
    })
}

/// Why a stack's calibrated card preview is out of date, if it is. Only a
/// one-shot-color stack whose build calibrated, or tried to, can be: a mono
/// stack never is, and `current` is not read for one.
fn preview_calibration_outdated(
    group: &StackGroupStatus,
    current: impl FnOnce() -> color_calibration::StackCalibrationSource,
) -> Option<String> {
    if group.output_channels != 3 || group.color_calibration.is_none() {
        return None;
    }
    color_calibration::calibration_outdated(
        group.color_calibration_basis.as_ref(),
        group.color_calibration.as_ref(),
        &current(),
    )
    .map(|reason| format!("{reason}; click Build current set to render the preview again"))
}

/// The pixel solve, layout and Gaia catalog for an OSC stack. A generated
/// mosaic uses its own canvas solve rather than an acquired reference frame.
fn osc_calibration_source<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    reference_image_id: Option<ImageId>,
    orientation: Option<StackSkyOrientation>,
    stack_path: &FsPath,
) -> color_calibration::StackCalibrationSource {
    let mosaic = canvas_astrometry::is_mosaic(orientation.as_ref());
    let solution = if mosaic {
        canvas_astrometry::solution(stack_path)
    } else {
        reference_image_id
            .and_then(|image_id| {
                ctx.astrometry_evidence().evidence_for_source(
                    ctx.catalog().cache_dir_path.as_path(),
                    image_id,
                    None,
                )
            })
            .and_then(|analysis| analysis.solution)
    };
    let catalog = state.astrometry().gaia_photometry_signature();
    let mosaic_retry_fingerprint = (mosaic && solution.is_none() && catalog.is_some())
        .then(|| state.astrometry().solve_retry_fingerprint());
    color_calibration::StackCalibrationSource {
        solve_error: mosaic
            .then(|| canvas_astrometry::failure(stack_path))
            .flatten(),
        mosaic_retry_fingerprint,
        reference_image_id,
        orientation,
        solution,
        catalog,
        camera: reference_image_id.and_then(|image_id| color::reference_camera(ctx, image_id)),
        spectra: state.astrometry().catalog_source(),
    }
}

fn validate_job_id(job_id: &str) -> Result<(), AppError> {
    if job_id.len() == 64 && job_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(AppError::BadRequest("Invalid stack preview job ID".into()))
    }
}

fn new_artifact_revision() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{nanos:x}-{:x}", std::process::id())
}

fn hex_digest(hasher: Sha256) -> String {
    let mut text = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut text, "{byte:02x}").expect("writing to a String cannot fail");
    }
    text
}

/// Log once, as a group starts, the frames left out before stacking and
/// why. Preparation runs on every preview request, so it cannot log them
/// without repeating itself.
fn log_excluded_frames<S: StackHost>(state: &Arc<S>, job_id: &str, group_index: usize) {
    let Some(job) = state.stack_previews().get(job_id) else {
        return;
    };
    let Some(group) = job.groups.get(group_index) else {
        return;
    };
    let excluded: Vec<_> = group
        .frames
        .iter()
        .filter(|frame| frame.disposition == "excluded")
        .collect();
    if excluded.is_empty() {
        return;
    }
    tracing::info!(
        job_id,
        group_index,
        target = %group.target_name,
        filter = %group.filter_name,
        "Stack left out {} of {} frames before stacking",
        excluded.len(),
        group.total_candidates
    );
    for frame in excluded {
        tracing::info!(
            job_id,
            group_index,
            image_id = frame.image_id,
            "Stack left out a frame: {}",
            frame.reason.as_deref().unwrap_or("no reason recorded")
        );
    }
}

fn excluded_decision(
    image: &AcquiredImage,
    scored: &ImageQualityResult,
    reason: String,
) -> StackFrameDecision {
    StackFrameDecision {
        quality_score: Some(scored.quality_score),
        ..excluded_decision_for(image.id, reason)
    }
}

fn excluded_decision_for(image_id: ImageId, reason: String) -> StackFrameDecision {
    StackFrameDecision {
        image_id: image_id.get(),
        disposition: "excluded".into(),
        reason: Some(reason),
        quality_score: None,
        matched_stars: None,
        registration_rms_pixels: None,
        registration_drift_pixels: None,
        registered_mapping: None,
        normalization_mean_gain: None,
        normalization_mean_offset: None,
        source_fingerprint: None,
        overlap_fraction: None,
        integrated_fraction: None,
        noise_sigma: None,
        integration_weight: None,
        comet: None,
    }
}

fn save_png_atomic(image: &image::DynamicImage, destination: &FsPath) -> Result<(), String> {
    let temporary = destination.with_extension(format!("{}.tmp.png", std::process::id()));
    image.save(&temporary).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, destination).map_err(|error| error.to_string())
}

fn persist_manifest(stack_root: &FsPath, job: &StackPreviewJob) -> Result<(), String> {
    let path = manifest_path(stack_root, &job.job_id);
    let parent = path
        .parent()
        .ok_or_else(|| "Stack manifest path has no parent".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(job).map_err(|error| error.to_string())?;
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

/// Each card that shows another stack, with the entry it showed before.
type MovedCards = Vec<(LatestStackPreviewGroup, LatestStackPreviewGroup)>;

/// What pointing a project's cards at a build changed.
#[derive(Default)]
struct CardChanges {
    moved: MovedCards,
    /// The cards of channels that had none before.
    first: Vec<LatestStackPreviewGroup>,
    /// Whether the cards show other stacks than before: a card moved, or one
    /// was added or removed.
    other_stacks: bool,
}

#[cfg(test)]
fn persist_latest_groups(stack_root: &FsPath, job: &StackPreviewJob) -> Result<MovedCards, String> {
    persist_latest_groups_with_exposures(stack_root, job, None).map(|changes| changes.moved)
}

/// Whether a skipped channel can no longer be stacked from its frames, so
/// the stack its card shows was built from frames the build now leaves out.
///
/// Only the build's own rules count: grades, quality regrades and the
/// accepted-only choice. A frame whose file is missing or that has no
/// matching calibration may come back, so the card keeps its stack then.
fn skipped_for_grades(group: &StackGroupStatus) -> bool {
    group.state == StackGroupState::Skipped
        && group.missing_files == 0
        && group.calibration_excluded == 0
}

/// Point the cards at a build's ready channels, and remove the card of a
/// channel the build skipped because fewer than two of its frames are still
/// eligible.
fn persist_latest_groups_with_exposures(
    stack_root: &FsPath,
    job: &StackPreviewJob,
    current: Option<&ProjectExposureGroups>,
) -> Result<CardChanges, String> {
    with_index_lock(stack_root, || {
        persist_latest_groups_locked(stack_root, job, current)
    })
}

fn persist_latest_groups_locked(
    stack_root: &FsPath,
    job: &StackPreviewJob,
    current: Option<&ProjectExposureGroups>,
) -> Result<CardChanges, String> {
    let in_project = |group: &&StackGroupStatus| {
        current.is_none_or(|current| group_matches_project_exposures(group, current))
    };
    let ready = job
        .groups
        .iter()
        .filter(|group| group.state == StackGroupState::Ready)
        .filter(in_project)
        .cloned()
        .collect::<Vec<_>>();
    let retired = job
        .groups
        .iter()
        .filter(|group| skipped_for_grades(group))
        .filter(in_project)
        .collect::<Vec<_>>();
    if ready.is_empty() && retired.is_empty() {
        return Ok(CardChanges::default());
    }

    let path = latest_path(stack_root, job.project_id);
    let mut latest = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LatestStackPreviews>(&bytes).ok())
        .filter(|value| value.database_id == job.database_id && value.project_id == job.project_id)
        .map(current_latest_stacks)
        .unwrap_or_else(|| LatestStackPreviews {
            schema_version: 2,
            database_id: job.database_id.clone(),
            project_id: job.project_id,
            updated_unix_seconds: 0,
            groups: Vec::new(),
        });
    let shown_before = stacks_shown(&latest);

    // Only successful current split builds retire obsolete split identities.
    // A toggle, failed build, or cached old request never discards another
    // family's remembered result. Keep the unsplit result for switching back.
    if let Some(current) = current
        && current.settings.split_exposure_groups
        && ready
            .iter()
            .any(|group| group_matches_project_exposures(group, current))
    {
        let mosaic = job
            .groups
            .iter()
            .any(|group| group.target_id == StackTarget::mosaic(job.project_id));
        latest.groups.retain(|entry| {
            (entry.group.target_id == StackTarget::mosaic(job.project_id)) != mosaic
                || entry.group.exposure_group.is_none()
                || group_matches_project_exposures(&entry.group, current)
        });
    }

    let before = latest.groups.len();
    latest.groups.retain(|entry| {
        !retired.iter().any(|group| {
            entry.group.target_id == group.target_id
                && entry.group.filter_name == group.filter_name
                && exposure_group_key(&entry.group) == exposure_group_key(group)
        })
    });
    // An automatic refresh finds the same skipped channel each time; once
    // its card is gone there is nothing to write.
    if ready.is_empty() && latest.groups.len() == before {
        return Ok(CardChanges::default());
    }

    let mut moved = Vec::new();
    let mut first = Vec::new();
    for group in ready {
        let replacement = LatestStackPreviewGroup {
            job_id: job.job_id.clone(),
            artifact_revision: job.artifact_revision.clone(),
            accepted_only: job.accepted_only,
            created_unix_seconds: job.created_unix_seconds,
            cache_version: job.cache_version,
            order: job.order,
            scoring: job.scoring,
            method: job.method,
            wbpp: None,
            osc: None,
            default_setup: None,
            group,
        };
        if let Some(existing) = latest.groups.iter_mut().find(|existing| {
            existing.group.target_id == replacement.group.target_id
                && existing.group.filter_name == replacement.group.filter_name
                && exposure_group_key(&existing.group) == exposure_group_key(&replacement.group)
        }) {
            if existing.job_id != replacement.job_id
                || existing.artifact_revision != replacement.artifact_revision
                || existing.group.index != replacement.group.index
            {
                moved.push((existing.clone(), replacement.clone()));
            }
            *existing = replacement;
        } else {
            first.push(replacement.clone());
            latest.groups.push(replacement);
        }
    }
    latest.groups.sort_by(|left, right| {
        left.group
            .target_name
            .cmp(&right.group.target_name)
            .then_with(|| left.group.filter_name.cmp(&right.group.filter_name))
            .then_with(|| left.group.target_id.cmp(&right.group.target_id))
            .then_with(|| exposure_group_key(&left.group).cmp(&exposure_group_key(&right.group)))
    });
    latest.updated_unix_seconds = chrono::Utc::now().timestamp();

    let parent = path
        .parent()
        .ok_or_else(|| "Latest stack preview path has no parent".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(&latest).map_err(|error| error.to_string())?;
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())?;
    Ok(CardChanges {
        moved,
        first,
        other_stacks: stacks_shown(&latest) != shown_before,
    })
}

/// The stacks a project's cards show: each one's build, its revision and its
/// place in the build.
fn stacks_shown(latest: &LatestStackPreviews) -> HashSet<(String, String, usize)> {
    latest
        .groups
        .iter()
        .map(|entry| {
            (
                entry.job_id.clone(),
                entry.artifact_revision.clone(),
                entry.group.index,
            )
        })
        .collect()
}

pub(crate) fn current_latest_stacks(mut latest: LatestStackPreviews) -> LatestStackPreviews {
    latest.groups.retain(|entry| {
        entry.cache_version == STACK_PREVIEW_CACHE_VERSION
            && entry
                .group
                .sky_orientation
                .as_ref()
                .is_some_and(StackSkyOrientation::is_current)
    });
    latest
}

fn exposure_group_key(group: &StackGroupStatus) -> Option<&str> {
    group
        .exposure_group
        .as_ref()
        .map(|group| group.key.as_str())
}

fn group_matches_project_exposures(
    group: &StackGroupStatus,
    current: &ProjectExposureGroups,
) -> bool {
    // A stack made on a comet matches as the stack of its frames' own
    // exposure group does.
    let key = exposure_group_key(group)
        .map(|key| psf_guard_core::exposure_groups::comet_base_key(key).unwrap_or(Some(key)))
        .unwrap_or(None);
    if !current.settings.split_exposure_groups {
        return key.is_none();
    }
    let Some(key) = key else {
        return false;
    };
    !group.input_images.is_empty()
        && group.input_images.iter().all(|image| {
            current
                .by_image
                .get(&image.image_id)
                .is_some_and(|group| group.key == key)
        })
}

pub(crate) fn current_project_latest_stacks(
    ctx: &dyn StackCatalog,
    project_id: ProjectId,
    latest: LatestStackPreviews,
) -> Result<LatestStackPreviews, AppError> {
    let mut latest = current_latest_stacks(latest);
    let (current, mosaic_groups) = ctx.catalog().read_blocking(|conn| {
        Ok::<_, AppError>((
            ctx.project_exposure_groups(conn, project_id)?,
            ctx.exposure_groups(conn, project_id, true)?,
        ))
    })?;
    latest.groups.retain(|entry| {
        group_matches_project_exposures(
            &entry.group,
            if entry.group.target_id == StackTarget::mosaic(project_id) {
                &mosaic_groups
            } else {
                &current
            },
        )
    });
    Ok(latest)
}

fn stack_dir(stack_root: &FsPath, job_id: &str) -> PathBuf {
    psf_stacking::hosted::stacks(stack_root).join(job_id)
}

fn manifest_path(stack_root: &FsPath, job_id: &str) -> PathBuf {
    stack_dir(stack_root, job_id).join("manifest.json")
}

/// Sweep every database's stack folder an hour apart: the sweep after each
/// build only reaches databases that still build. Each pass also drops the
/// indices of projects a catalog no longer has. The first pass waits ten
/// minutes, past the journal restore. Holds the state weakly, so a server
/// the desktop app restarted stops its janitor with it.
pub fn spawn_janitor<S: StackHost>(state: &Arc<S>) {
    psf_guard_core::schedule::every(
        state,
        "stack folder sweep",
        psf_guard_core::schedule::Every::after(
            std::time::Duration::from_secs(10 * 60),
            std::time::Duration::from_secs(60 * 60),
        ),
        |state| async move {
            for ctx in state.all_stacks() {
                if state.shutdown().is_stopping() {
                    return;
                }
                // A sweep under way finishes the files it is moving.
                let work = state.shutdown().hold(format!(
                    "stack folder sweep (db={})",
                    ctx.catalog().id.as_str()
                ));
                let state = Arc::clone(&state);
                let _ = tokio::task::spawn_blocking(move || {
                    let _work = work;
                    sweep_database(state.as_ref(), &ctx)
                })
                .await;
            }
        },
    );
}

/// Move a merged project's stacks onto the project it merged into, so the
/// sweep does not take them as a gone project's.
pub fn move_project_stacks(ctx: &dyn StackCatalog, from: ProjectId, to: ProjectId) {
    janitor::move_project_indices(ctx.catalog().stack_root.as_path(), from, to);
}

/// Drop a deleted project's stack indices at once: Target Scheduler gives
/// its Id to the next project, which must not inherit them before the sweep.
pub fn forget_project_stacks(catalog: &psf_guard_core::catalog::Catalog, project_id: ProjectId) {
    with_index_lock(catalog.stack_root.as_path(), || {
        janitor::drop_project_indices(catalog.stack_root.as_path(), project_id)
    });
}

/// Run `change` while no other read, change and write of this database's
/// stack indices runs. Builds, WBPP imports, color previews, target and
/// project moves and the sweep each rewrite a whole index file, so two at
/// once would lose one's change. Nothing inside `change` may take the lock
/// again.
pub(crate) fn with_index_lock<T>(stack_root: &FsPath, change: impl FnOnce() -> T) -> T {
    static LOCKS: std::sync::LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
        std::sync::LazyLock::new(Default::default);
    let lock = LOCKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(stack_root.to_path_buf())
        .or_default()
        .clone();
    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    change()
}

/// Move a target's stacks to the project it moved to, so its stack previews
/// stay with it. Returns how many index entries moved.
pub fn move_target_stacks(
    ctx: &dyn StackCatalog,
    target_id: TargetId,
    from: ProjectId,
    to: ProjectId,
) -> usize {
    janitor::move_target_indices(ctx.catalog().stack_root.as_path(), target_id, from, to)
}

/// Remove a merged-away target's stacks from its project's indices.
/// Returns how many index entries were removed.
pub fn drop_merged_target_stacks(
    ctx: &dyn StackCatalog,
    project: ProjectId,
    target_id: TargetId,
) -> usize {
    janitor::drop_target_entries(ctx.catalog().stack_root.as_path(), project, target_id)
}

/// Each target's project and name, by target ID.
type TargetsById = HashMap<TargetId, (ProjectId, String)>;

/// Each target's project and name, for moving stacks after their target.
/// A target without a project is left out.
fn targets_by_id(conn: &rusqlite::Connection) -> rusqlite::Result<TargetsById> {
    let mut statement = conn.prepare("SELECT Id, projectid, name FROM target")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, TargetId>(0)?,
            row.get::<_, Option<ProjectId>>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })?;
    let mut targets = HashMap::new();
    for row in rows {
        if let (id, Some(project), name) = row? {
            targets.insert(id, (project, name.unwrap_or_default()));
        }
    }
    Ok(targets)
}

fn sweep_database<S: StackHost>(state: &S, ctx: &dyn StackCatalog) {
    let read = ctx.catalog().read_blocking(|connection| {
        let live = connection
            .prepare("SELECT Id FROM project")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, i32>(0))?
                    .collect::<rusqlite::Result<_>>()
            })
            .ok();
        let targets = targets_by_id(connection)
            .inspect_err(|error| {
                tracing::warn!(db = %ctx.catalog().id.as_str(), "Could not read targets for the stack sweep: {error}")
            })
            .ok();
        Ok::<_, anyhow::Error>((live, targets))
    });
    let Ok((live_projects, projects_of_targets)) = read else {
        return;
    };
    let (live_projects, projects_of_targets): (
        Option<std::collections::HashSet<i32>>,
        Option<TargetsById>,
    ) = (live_projects, projects_of_targets);
    // A build that finished while its target moved wrote to the old
    // project's index.
    let rehomed = projects_of_targets
        .as_ref()
        .map(|targets| {
            janitor::rehome_moved_target_entries(ctx.catalog().stack_root.as_path(), targets)
        })
        .unwrap_or(0);
    if rehomed > 0 {
        tracing::info!(
            db = %ctx.catalog().id.as_str(),
            stack_entries = rehomed,
            "Moved stack previews to the projects their targets moved to"
        );
    }
    let orphaned = live_projects
        .as_ref()
        .map(|live| janitor::drop_orphaned_indices(ctx.catalog().stack_root.as_path(), live))
        .unwrap_or(0);
    if orphaned > 0 {
        tracing::info!(
            db = %ctx.catalog().id.as_str(),
            orphaned_indices = orphaned,
            "Dropped the stack indices of projects the catalog no longer has"
        );
    }
    state
        .stack_previews()
        .prune_cache(ctx.catalog().stack_root.as_path());
    master_cleanup::sweep(state, ctx.catalog(), std::time::SystemTime::now());
}

/// Every `<prefix>*.json` index in a folder, or the first that could not be
/// read or parsed. A missing folder holds none.
pub(crate) fn try_read_indices<T: serde::de::DeserializeOwned>(
    directory: &FsPath,
    prefix: &str,
) -> Result<Vec<T>, PathBuf> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(directory.to_path_buf()),
    };
    let mut indices = Vec::new();
    for entry in entries.flatten() {
        let named = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(prefix) && name.ends_with(".json"));
        if !named {
            continue;
        }
        let path = entry.path();
        let parsed = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        match parsed {
            Some(index) => indices.push(index),
            None => return Err(path),
        }
    }
    Ok(indices)
}

/// Parse every `latest-project-*.json` directly inside a directory,
/// skipping any that cannot be read.
pub(crate) fn read_latest_indices<T: serde::de::DeserializeOwned>(directory: &FsPath) -> Vec<T> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("latest-project-") && name.ends_with(".json"))
        })
        .filter_map(|entry| std::fs::read(entry.path()).ok())
        .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
        .collect()
}

/// One target's finished stacks, as the alerts job reads them.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetStacks {
    pub project_id: ProjectId,
    pub target_id: StackTarget,
    pub target_name: String,
    /// What each filter's finished stacks integrate.
    pub filters: std::collections::BTreeMap<String, Integration>,
}

/// What a filter's finished stacks integrate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Integration {
    /// Exposure time, in seconds. Zero when the frames' metadata gives no
    /// exposure time.
    pub seconds: f64,
    pub frames: usize,
}

/// The finished stacks of every target whose project's stack index was
/// written at or after `since` (Unix seconds). Mosaics are left out. An index
/// written before `since` is not read.
pub fn finished_target_stacks(ctx: &dyn StackCatalog, since: i64) -> Vec<TargetStacks> {
    let directory = psf_stacking::hosted::stacks(ctx.catalog().stack_root.as_path());
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    let written_since = |entry: &std::fs::DirEntry| {
        entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|modified| modified.as_secs() as i64 >= since)
    };
    let mut targets: std::collections::BTreeMap<StackTarget, TargetStacks> =
        std::collections::BTreeMap::new();
    for entry in entries.flatten() {
        let is_index = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("latest-project-") && name.ends_with(".json"));
        if !is_index || !written_since(&entry) {
            continue;
        }
        let Some(latest) = std::fs::read(entry.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<LatestStackPreviews>(&bytes).ok())
        else {
            continue;
        };
        if latest.database_id != ctx.catalog().id.as_str() {
            continue;
        }
        let project_id = latest.project_id;
        for entry in current_latest_stacks(latest).groups {
            let group = entry.group;
            if group.target_id.target().is_none() || group.state != StackGroupState::Ready {
                continue;
            }
            let target = targets
                .entry(group.target_id)
                .or_insert_with(|| TargetStacks {
                    project_id,
                    target_id: group.target_id,
                    target_name: group.target_name.clone(),
                    filters: std::collections::BTreeMap::new(),
                });
            let integration = target.filters.entry(group.filter_name).or_default();
            integration.seconds += group.total_exposure_seconds;
            integration.frames += group.accepted_frames;
        }
    }
    targets.into_values().collect()
}

/// A picture of a target's stacks for a message: its newest color preview,
/// or else the card preview of its filter with the most integration time.
pub fn target_stack_picture(
    ctx: &dyn StackCatalog,
    project_id: ProjectId,
    target_id: StackTarget,
) -> Option<PathBuf> {
    if let Some(color) = color::target_color_picture(ctx, project_id, target_id) {
        return Some(color);
    }
    let bytes = std::fs::read(latest_path(ctx.catalog().stack_root.as_path(), project_id)).ok()?;
    let latest: LatestStackPreviews = serde_json::from_slice(&bytes).ok()?;
    current_latest_stacks(latest)
        .groups
        .into_iter()
        .filter(|entry| {
            entry.group.target_id == target_id && entry.group.state == StackGroupState::Ready
        })
        .max_by(|a, b| {
            a.group
                .total_exposure_seconds
                .total_cmp(&b.group.total_exposure_seconds)
        })
        .map(|entry| {
            preview_path(
                ctx.catalog().stack_root.as_path(),
                &entry.job_id,
                entry.group.index,
            )
        })
        .filter(|path| path.is_file())
}

fn latest_path(stack_root: &FsPath, project_id: ProjectId) -> PathBuf {
    psf_stacking::hosted::stacks(stack_root).join(format!("latest-project-{project_id}.json"))
}

fn preview_path(stack_root: &FsPath, job_id: &str, group_index: usize) -> PathBuf {
    stack_dir(stack_root, job_id).join(format!("group-{group_index}.png"))
}

fn original_preview_path(stack_root: &FsPath, job_id: &str, group_index: usize) -> PathBuf {
    stack_dir(stack_root, job_id).join(format!("group-{group_index}-original.png"))
}

fn fits_path(stack_root: &FsPath, job_id: &str, group_index: usize) -> PathBuf {
    stack_dir(stack_root, job_id).join(format!("group-{group_index}.fits"))
}

/// A group's progressive signal-to-noise curve, as JSON beside its FITS. It
/// lives inside the job directory, so the cache janitor sweeps it with the
/// rest of the job.
fn snr_path(stack_root: &FsPath, job_id: &str, group_index: usize) -> PathBuf {
    stack_dir(stack_root, job_id).join(format!("group-{group_index}-snr.json"))
}

/// Where a group's raw frames clipped, as a mono FITS beside its stack on
/// the same grid: each pixel's clipped share of its observations, between 0
/// and 1. Absent when nothing clipped, the sensor's saturation level is
/// unknown, or the stack was built before PSF Guard kept it. It lives inside the job
/// directory, so the cache janitor sweeps it with the rest of the job.
fn clipped_path(stack_root: &FsPath, job_id: &str, group_index: usize) -> PathBuf {
    clipped_path_beside(&fits_path(stack_root, job_id, group_index))
}

/// The clipped map beside the stack FITS at `fits`: `group-2.fits` keeps
/// it in `group-2-clipped.fits`. A processing run knows only its stack's
/// FITS, so it finds the map this way.
fn clipped_path_beside(fits: &FsPath) -> PathBuf {
    let stem = fits.file_stem().unwrap_or_default().to_string_lossy();
    fits.with_file_name(format!("{stem}-clipped.fits"))
}

/// A group's coverage and rejection maps, beside its stack: how many frames
/// reached each part of the stack and how many samples the stack left out
/// there. Absent when the stack was built before PSF Guard kept them. The
/// file lives inside the job directory, so the cache janitor sweeps it with
/// the rest of the job.
fn stack_maps_path(stack_root: &FsPath, job_id: &str, group_index: usize) -> PathBuf {
    stack_maps_path_beside(&fits_path(stack_root, job_id, group_index))
}

/// The clipped map [`write_clipped`] wrote at `path`, or `None` when there
/// is none. One that cannot be read is logged and treated as absent: the
/// stack still calibrates, only without rendering clipped cores neutral.
pub(crate) fn read_clipped(path: &FsPath) -> Option<seiza_stacking::LinearImage> {
    psf_studio_core::prepare::read_clipping_map(path).unwrap_or_else(|error| {
        tracing::warn!("Ignoring a clipped map: {error}");
        None
    })
}

/// Publish the curve beside the stack, through a temporary name like every
/// other artifact. The caller exposes its URL only after this succeeds.
fn write_snr_artifact(path: &FsPath, progressive: &snr::ProgressiveSnr) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "stack SNR path has no parent".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec_pretty(progressive).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("{}.tmp.json", std::process::id()));
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    Ok(())
}

fn publish_snr_artifact(
    path: &FsPath,
    progressive: &snr::ProgressiveSnr,
    url: String,
) -> Option<String> {
    match write_snr_artifact(path, progressive) {
        Ok(()) => Some(url),
        Err(error) => {
            tracing::warn!("Failed to write the stack SNR curve: {error}");
            None
        }
    }
}

#[cfg(test)]
mod tests;
