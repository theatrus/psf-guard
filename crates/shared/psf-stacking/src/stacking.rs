//! Stacking a channel: its reference, its integration and its checkpoint.
//!
//! [`integrate::integrate_channel`] takes a group of prepared lights and
//! their calibration plan and writes the channel's stack. It reads no
//! catalog; whoever runs it hears what happens through
//! [`integrate::ChannelEvents`]. PSF Guard's server, a worker on another
//! machine and PSF Studio all stack with it. [`channel`] has the steps
//! the server and PSF Studio take before it: the group's calibration and
//! the checkpoint its build extends.

pub mod channel;
pub mod execution;
pub mod final_integration;
pub mod gpu;
pub mod integrate;
pub mod maps;
pub mod method;
pub mod method_choices;
pub mod mosaic;
pub mod reference;
pub mod resume;
pub mod snr;

pub use crate::hosted::SEIZA_STACKING_OUTPUT_VERSION;
pub use gpu::StackGpu;
pub use method::{StackDrizzle, StackFinalPass, StackMethod, StackReference, StackWeighting};
pub use method_choices::{method_choices, METHOD_DETAILS};

use crate::concurrency::Stop;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path as FsPath, PathBuf};
use std::time::UNIX_EPOCH;

/// Which calibration sessions get the spatial impulse filter.
///
/// A dark master subtracts hot pixels with real measurements; a session
/// without one has only the filter. Calibration switched off means the
/// user asked for raw frames, so nothing is filtered.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionCosmetics {
    pub per_session: Vec<Option<seiza_stacking::ImpulseFilterOptions>>,
    /// The filter for a frame whose session masters were refused and that
    /// stacked raw: nothing subtracted its hot pixels either.
    pub bypassed: Option<seiza_stacking::ImpulseFilterOptions>,
}

impl SessionCosmetics {
    pub fn for_plan(
        plan: &crate::calibration::CalibrationPlan,
        mode: crate::calibration::CalibrationMode,
    ) -> Self {
        Self {
            per_session: plan
                .sessions
                .iter()
                .map(|session| impulse_filter_for(mode, session.applied.dark_master.is_some()))
                .collect(),
            bypassed: impulse_filter_for(mode, false),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn none(sessions: usize) -> Self {
        Self {
            per_session: vec![None; sessions],
            bypassed: None,
        }
    }

    /// The filter for one frame: its session's, or the raw-frame filter
    /// when its masters were bypassed.
    pub fn for_frame(
        &self,
        session: usize,
        calibration_bypassed: bool,
    ) -> Option<seiza_stacking::ImpulseFilterOptions> {
        if calibration_bypassed {
            return self.bypassed;
        }
        self.per_session.get(session).copied().flatten()
    }

    /// The one filter the live stacker can hold for the whole group: set
    /// only when every session lacks a dark, as before sessions could differ.
    pub fn whole_group(&self) -> Option<seiza_stacking::ImpulseFilterOptions> {
        if !self.per_session.is_empty() && self.per_session.iter().all(Option::is_some) {
            self.per_session[0]
        } else {
            None
        }
    }

    /// What the calibration card says about hot pixels, if anything.
    pub fn card_note(&self) -> Option<String> {
        let filtered = self.per_session.iter().filter(|c| c.is_some()).count();
        let sessions = self.per_session.len();
        match filtered {
            0 => None,
            n if n == sessions => {
                Some("Hot pixels suppressed in each light (no dark master to subtract them)".into())
            }
            n => Some(format!(
                "Hot pixels suppressed in {n} of {sessions} calibration sessions, the ones \
                 with no dark master to subtract them"
            )),
        }
    }
}

pub fn impulse_filter_for(
    mode: crate::calibration::CalibrationMode,
    has_dark_master: bool,
) -> Option<seiza_stacking::ImpulseFilterOptions> {
    (!has_dark_master && mode != crate::calibration::CalibrationMode::Off)
        .then(seiza_stacking::ImpulseFilterOptions::default)
}

pub const STACK_BYTES_PER_OUTPUT_SAMPLE: u64 = 96;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackFrameDecision {
    pub image_id: i32,
    #[cfg_attr(
        feature = "ts",
        ts(type = "'excluded' | 'reference' | 'accepted' | 'rejected'")
    )]
    pub disposition: String,
    pub reason: Option<String>,
    pub quality_score: Option<f64>,
    pub matched_stars: Option<usize>,
    pub registration_rms_pixels: Option<f64>,
    pub registration_drift_pixels: Option<f64>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(type = "unknown"))]
    pub registered_mapping: Option<seiza_stacking::RegisteredFrameMapping>,
    #[serde(default)]
    pub normalization_mean_gain: Option<f32>,
    #[serde(default)]
    pub normalization_mean_offset: Option<f32>,
    #[serde(default)]
    pub source_fingerprint: Option<String>,
    pub overlap_fraction: Option<f32>,
    pub integrated_fraction: Option<f32>,
    /// Per-channel noise Seiza measured on this frame after normalization.
    /// Present only for an admitted frame of a noise-weighted stack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub noise_sigma: Option<Vec<f32>>,
    /// Per-channel weight this frame carried in the stack mean. Present only
    /// for an admitted frame of a noise-weighted stack; the reference weighs
    /// 1. The final rejection pass replays with exactly these weights.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub integration_weight: Option<Vec<f32>>,
    /// How a stack made on a comet placed this admitted frame. Absent for a
    /// stack made on the stars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub comet: Option<StackFrameComet>,
}

/// How a stack made on a comet placed one frame, in the reference frame's
/// pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackFrameComet {
    /// How far the frame was moved after its stars were registered: the
    /// comet's motion between the reference's time and this frame's.
    pub shift: (f64, f64),
    /// Where the frame's nucleus was measured once moved, less where the
    /// reference's was: how far the comet's track missed. Absent when
    /// either nucleus could not be measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub nucleus_offset: Option<(f64, f64)>,
}

/// Convention recorded when a stack keeps the rotation of its reference frame.
/// The stored mapping is the identity, so every consumer of `source_to_output`
/// works the same way for an oriented and an unoriented stack.
pub const SOURCE_ORIENTATION_NAME: &str = "source_frame";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackSkyOrientation {
    #[cfg_attr(feature = "ts", ts(type = "'north_up_east_left' | 'source_frame'"))]
    pub convention: String,
    pub version: u32,
    pub source: String,
    pub output_width: usize,
    pub output_height: usize,
    pub source_to_output: seiza_stacking::AffineTransform,
}

impl StackSkyOrientation {
    /// The mapping recorded when the integration is published in the reference
    /// frame's own rotation. `decided_by` names the anchor that chose it.
    pub fn source_frame(width: usize, height: usize, decided_by: &str) -> Self {
        Self {
            convention: SOURCE_ORIENTATION_NAME.into(),
            version: seiza_stacking::SKY_ORIENTATION_VERSION,
            source: decided_by.into(),
            output_width: width,
            output_height: height,
            source_to_output: seiza_stacking::AffineTransform::IDENTITY,
        }
    }

    /// The mapping recorded when the integration is turned half a turn out of
    /// the reference frame's rotation.
    pub fn source_frame_half_turn(width: usize, height: usize, decided_by: &str) -> Self {
        Self {
            source_to_output: half_turn_transform(width, height),
            ..Self::source_frame(width, height, decided_by)
        }
    }

    /// Whether this record still describes how the current code lays out a
    /// stack. Artifacts written before stacks recorded a mapping fail here.
    pub fn is_current(&self) -> bool {
        self.version == seiza_stacking::SKY_ORIENTATION_VERSION
            && matches!(
                self.convention.as_str(),
                seiza_stacking::SKY_ORIENTATION_NAME | SOURCE_ORIENTATION_NAME
            )
    }
}

/// A concrete scoring-policy snapshot attached to every stack artifact.
/// Unlike the request overrides, every penalty has a value and disabled
/// absolute limits are explicit, making persisted artifacts comparable.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default)]
pub struct StackScoringSettings {
    pub penalty_satellite: f64,
    pub penalty_pointing: f64,
    pub penalty_temporal: f64,
    pub penalty_hfr_rise: f64,
    pub penalty_star_loss: f64,
    pub hfr_reject_above: Option<f64>,
    pub star_count_reject_below: Option<f64>,
    /// Left out at its default, so settings recorded before it existed read
    /// and compare the same.
    #[serde(skip_serializing_if = "StarSource::is_default")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub star_source: StarSource,
}

/// How far the final rejection pass has got: reading each admitted frame
/// once, then integrating, two stages. A pass with no room for its scratch
/// files reads each frame once per pass instead, three passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FinalPassProgress {
    /// 1-based.
    pub pass: usize,
    pub passes: usize,
    /// Frames read in this pass, 1-based.
    pub frame: usize,
    pub frames: usize,
}

impl FinalPassProgress {
    pub fn done(&self) -> usize {
        (self.pass.saturating_sub(1)) * self.frames + self.frame
    }

    pub fn total(&self) -> usize {
        self.passes * self.frames
    }
}

/// Calibrate the lights pushed next with a session's masters, judged under
/// its gate: the rig tolerances its masters were matched by. The gate goes
/// first, so the masters are never weighed under another session's.
/// Frames already admitted keep the gate they were admitted under.
pub fn use_session(
    stacker: &mut seiza_stacking::LiveStacker,
    session: &crate::calibration::CalibrationSession,
) -> seiza_stacking::Result<()> {
    stacker.set_match_tolerances(session.match_tolerances)?;
    stacker.set_calibration(session.masters.clone())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PreparedFrame {
    pub image_id: i32,
    #[serde(default)]
    pub target_id: i32,
    pub acquired_date: Option<i64>,
    pub quality_score: Option<f64>,
    pub path: PathBuf,
    pub source_fingerprint: String,
    pub expected_target: Option<(f64, f64)>,
    /// Exposure length from the catalog, for weighting the orientation vote
    /// and totalling a group's integration time.
    ///
    /// Taken from the record rather than the opened frame: the stacking
    /// pipeline opens frames on its own threads and reports back only the
    /// disposition, and PSF Guard already knows this from the import.
    pub exposure_seconds: f64,
    /// The fingerprint of the copy a worker reads, when it is not this
    /// server's file. The final pass checks that copy did not change;
    /// `source_fingerprint` stays this server's, which the decisions and
    /// the checkpoint record.
    #[serde(skip)]
    pub read_fingerprint: Option<String>,
}

impl PreparedFrame {
    /// The fingerprint the file at `path` has while it is stacked.
    pub fn fingerprint_while_read(&self) -> &str {
        self.read_fingerprint
            .as_deref()
            .unwrap_or(&self.source_fingerprint)
    }
}

/// A temporary file's tag, unique to this write: the process id and a
/// counter. Two writers of one cache entry, such as a channel card and a
/// color build in the quick lane, never write the same temporary file.
pub fn temporary_tag() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{next}", std::process::id())
}

/// The decision recorded for a frame that did not reach the accumulator,
/// whether the stack turned it away or it could not be read at all.
pub fn rejected_decision(frame: &PreparedFrame, reason: String) -> StackFrameDecision {
    StackFrameDecision {
        image_id: frame.image_id,
        disposition: "rejected".into(),
        reason: Some(reason),
        quality_score: frame.quality_score,
        matched_stars: None,
        registration_rms_pixels: None,
        registration_drift_pixels: None,
        registered_mapping: None,
        normalization_mean_gain: None,
        normalization_mean_offset: None,
        source_fingerprint: Some(frame.source_fingerprint.clone()),
        overlap_fraction: None,
        integrated_fraction: None,
        noise_sigma: None,
        integration_weight: None,
        comet: None,
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PreparedGroup {
    pub index: usize,
    #[serde(default)]
    pub mosaic: bool,
    #[serde(default)]
    pub mosaic_panels: Vec<i32>,
    /// The panel a mosaic's canvas is laid out around, by its target ID:
    /// its reference frame anchors the canvas's projection and levels.
    /// `None` is the panel with the lowest target ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mosaic_anchor: Option<i32>,
    /// The mode this channel calibrates under: its request override, or the
    /// request-wide mode.
    pub calibration: crate::calibration::CalibrationMode,
    /// Captured with the cache key, so a settings save cannot change a queued job.
    pub flat_star_masking: bool,
    /// The lights' overscan geometry, captured with the cache key: every
    /// raw light is trimmed to its optical area and levelled as it is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overscan: Option<seiza_stacking::Overscan>,
    /// The filters set for the lights' rig, which the stack's header
    /// records. They change no pixel, so the cache key leaves them out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<psf_studio_core::filter_sets::FilterSets>,
    pub frames: Vec<PreparedFrame>,
    /// The comet this channel stacks on, for a comet target's second stack
    /// of the channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comet: Option<PreparedComet>,
    /// Set when the frames are from several telescopes, each one's get a
    /// stack of their own, and those stacks are fused. A worker stacks one
    /// telescope's frames at a time, so it never receives this.
    #[serde(skip)]
    pub fusion: Option<PreparedFusion>,
}

/// How a [`PreparedGroup`] is stacked by telescope and fused.
#[derive(Debug, Clone)]
pub struct PreparedFusion {
    /// Two telescopes or more, the one with the most frames first.
    pub telescopes: Vec<PreparedTelescope>,
    /// The part of the sky the fused stack covers.
    pub cover: crate::fuse::Cover,
}

/// One telescope's frames of a [`PreparedGroup`].
#[derive(Debug, Clone)]
pub struct PreparedTelescope {
    /// What a person calls the telescope, different for each of a group's.
    pub label: String,
    /// The telescope in the name of its checkpoint, the same from one build
    /// to the next.
    pub file_part: String,
    /// The catalog ids of its frames.
    pub image_ids: Vec<i32>,
    /// The headers of its frames.
    pub lights: Vec<crate::frame_headers::FrameMeta>,
    /// The mosaic's panels the frames are of. Empty for one target.
    pub panels: Vec<i32>,
}

impl PreparedGroup {
    /// The frames of one of the group's telescopes as a group of their own,
    /// with that telescope's overscan and filters.
    pub fn of_telescope(&self, telescope: &PreparedTelescope) -> Self {
        let frames: Vec<PreparedFrame> = self
            .frames
            .iter()
            .filter(|frame| telescope.image_ids.contains(&frame.image_id))
            .cloned()
            .collect();
        let first = frames.first().map(|frame| frame.path.as_path());
        Self {
            overscan: first.and_then(crate::calibration::overscan::geometry_for_path),
            filters: first.and_then(crate::calibration::rig_filters::for_path),
            mosaic: telescope.panels.len() > 1,
            mosaic_panels: telescope.panels.clone(),
            frames,
            fusion: None,
            ..self.clone()
        }
    }
}

/// The comet a channel stacks on: its name, and once the reference is
/// solved, its track across the reference, which a worker stacking the
/// channel receives with the group.
#[derive(Clone, Serialize, Deserialize)]
pub struct PreparedComet {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<seiza_stacking::CometTrack>,
    /// Where the track puts the nucleus in the reference frame, in its
    /// pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_nucleus: Option<(f64, f64)>,
    /// The reference frame's mid-exposure, as a Julian date in UTC: the
    /// moment the stack holds the comet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_julian_date: Option<f64>,
    /// What the card shows of the placed track. Not sent to a worker.
    #[serde(skip)]
    pub placed: Option<PlacedCometSummary>,
}

#[derive(Clone)]
pub struct PlacedCometSummary {
    pub nucleus: (f64, f64),
    pub pixels_per_hour: (f64, f64),
    pub from_site: bool,
}

/// Weighs how much integrated exposure faces the same way as the reference
/// frame against how much faces half a turn away.
///
/// A German equatorial mount turns the field 180 degrees across a meridian
/// flip. Registration matches star triangles at any angle, so both halves of
/// such a night stack cleanly, but the reference frame alone decides which way
/// up the result comes out — and the reference is the best-scoring frame, which
/// may sit on either side of the flip and may move between rebuilds. Following
/// the exposure instead keeps the published stack facing the way most of the
/// night was shot, and keeps it there when scores change.
#[derive(Debug, Default)]
pub struct OrientationVote {
    pub upright: f64,
    pub half_turned: f64,
}

impl OrientationVote {
    /// Count one integrated frame at its registered rotation. Frames without a
    /// usable exposure time count once each, so a session that records no
    /// exposure still votes by frame.
    pub fn add(&mut self, rotation_radians: f64, exposure_seconds: f64) {
        let weight = if exposure_seconds > 0.0 {
            exposure_seconds
        } else {
            1.0
        };
        if is_half_turn(rotation_radians) {
            self.half_turned += weight;
        } else {
            self.upright += weight;
        }
    }

    /// Whether most of the integrated exposure sits half a turn from the
    /// reference frame. A tie keeps the reference frame's own rotation.
    pub fn prefers_half_turn(&self) -> bool {
        self.half_turned > self.upright
    }
}

/// What decided which way up a stack was published. Recorded so a reader can
/// tell an anchored choice from a guess.
pub mod orientation_source {
    /// The reference frame's own solved or embedded sky rotation.
    pub const SKY_ANCHOR: &str = "sky_anchor";
    /// The reference frame's side of the pier.
    pub const PIER_SIDE: &str = "pier_side";
    /// Which way most of the stack's own exposure faced.
    pub const EXPOSURE_MAJORITY: &str = "exposure_majority";
}

/// Whether the finished stack should be turned half a turn, and what decided
/// it.
///
/// An anchored reference frame is absolute, so every channel of a target
/// reaches the same answer on its own and the cards agree. The exposure
/// majority is only relative to the stack's own reference frame: it keeps one
/// stack self-consistent but cannot make two of them agree, so it is the last
/// resort.
pub fn half_turn_decision(
    anchor: Option<(bool, &'static str)>,
    vote: &OrientationVote,
) -> (bool, &'static str) {
    match anchor {
        Some((north_up, source)) => (!north_up, source),
        None => (
            vote.prefers_half_turn(),
            orientation_source::EXPOSURE_MAJORITY,
        ),
    }
}

/// Whether a registered rotation lies closer to half a turn than to none.
/// Ordinary field rotation and guiding drift stay near zero; only a meridian
/// flip lands a frame out here.
pub fn is_half_turn(rotation_radians: f64) -> bool {
    if !rotation_radians.is_finite() {
        return false;
    }
    let wrapped = rotation_radians.rem_euclid(std::f64::consts::TAU);
    let from_upright = wrapped.min(std::f64::consts::TAU - wrapped);
    from_upright > std::f64::consts::FRAC_PI_2
}

/// Turn a row-major, channel-interleaved image half a turn about its centre.
/// This is an exact reversal of the pixel order, so it costs no resampling and
/// loses no accuracy.
pub fn half_turn(mut image: seiza_stacking::LinearImage) -> seiza_stacking::LinearImage {
    let channels = image.channels;
    let mut turned = Vec::with_capacity(image.data.len());
    for pixel in image.data.chunks_exact(channels).rev() {
        turned.extend_from_slice(pixel);
    }
    image.data = turned;
    image
}

/// The source-to-output mapping matching [`half_turn`]: pixel `(0, 0)` lands at
/// the far corner and the grid keeps its size.
pub fn half_turn_transform(width: usize, height: usize) -> seiza_stacking::AffineTransform {
    seiza_stacking::AffineTransform {
        matrix: [[-1.0, 0.0], [0.0, -1.0]],
        translation_x: width.saturating_sub(1) as f64,
        translation_y: height.saturating_sub(1) as f64,
    }
}

pub fn source_fingerprint(path: &FsPath) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    if let Ok(metadata) = path.metadata() {
        hasher.update(metadata.len().to_le_bytes());
        if let Ok(modified) = metadata.modified()
            && let Ok(duration) = modified.duration_since(UNIX_EPOCH)
        {
            hasher.update(duration.as_secs().to_le_bytes());
            hasher.update(duration.subsec_nanos().to_le_bytes());
        }
    }
    let mut output = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut output, "{byte:02x}").expect("writing to a String cannot fail");
    }
    output
}

/// Write `clipped` to `path` through a temporary file, or remove what is
/// there when there is no map, so a stale one never outlives its stack.
pub fn write_clipped(
    path: &FsPath,
    clipped: Option<&seiza_stacking::LinearImage>,
) -> Result<(), String> {
    let Some(clipped) = clipped else {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!(
                "Cannot remove the stale clipped map {}: {error}",
                path.display()
            )),
            _ => Ok(()),
        };
    };
    let temporary = path.with_extension(format!("{}.tmp.fits", std::process::id()));
    seiza_stacking::write_processed_image_fits_f32(&temporary, clipped, &[], &[])
        .map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

/// The exposure the accumulator has taken so far. Turned-away frames carry no
/// rotation and contribute none of their time.
pub fn integrated_exposure(ledger: &[resume::ResumeFrame]) -> f64 {
    ledger
        .iter()
        .filter(|frame| frame.rotation_radians.is_some())
        .map(|frame| frame.exposure_seconds)
        .sum()
}

pub fn accepted_exposures(ledger: &[resume::ResumeFrame]) -> Vec<f64> {
    ledger
        .iter()
        .filter(|frame| frame.rotation_radians.is_some())
        .map(|frame| frame.exposure_seconds)
        .collect()
}

/// Which measurement of a frame's stars and HFR scoring prefers: what the
/// capture software (N.I.N.A.) recorded, or what PSF Guard's quality scan
/// measured. The two use different detectors, so their values differ.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum StarSource {
    /// PSF Guard's quality scan.
    #[default]
    Scan,
    /// The capture software's recorded values.
    Capture,
}

impl StarSource {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The other source.
    pub fn other(self) -> Self {
        match self {
            Self::Scan => Self::Capture,
            Self::Capture => Self::Scan,
        }
    }

    /// How the source reads in a reject reason.
    pub fn label(self) -> &'static str {
        match self {
            Self::Scan => "PSF Guard",
            Self::Capture => "N.I.N.A.",
        }
    }
}

impl Default for StackScoringSettings {
    /// The calibrated policy: every penalty at its calibrated scale, no
    /// absolute limits, and stars as PSF Guard's quality scan measured
    /// them. PSF Guard's sequence analyzer starts from the same values, and
    /// a test there holds the two together.
    fn default() -> Self {
        Self {
            penalty_satellite: 1.0,
            penalty_pointing: 1.0,
            penalty_temporal: 1.0,
            penalty_hfr_rise: 1.0,
            penalty_star_loss: 1.0,
            hfr_reject_above: None,
            star_count_reject_below: None,
            star_source: StarSource::default(),
        }
    }
}
