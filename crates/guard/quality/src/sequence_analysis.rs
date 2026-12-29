//! Sequence scoring and issue classification.
//!
//! This file has the types the parts share: a frame's metrics, the evidence
//! each scan adds to them, and a frame's result. The parts are the files
//! under `sequence_analysis/`.

use psf_stacking::ids::{ImageId, TargetId};
use serde::{Deserialize, Serialize};

mod analyzer;
mod astrometry;
mod config;
mod issues;
mod limits;
mod metadata;
mod overlay;
pub mod overrides;
mod pointing;
mod scoring;
mod stars;
mod target_context;
mod temporal;

pub use analyzer::SequenceAnalyzer;
pub use astrometry::{astrometry_metrics_from_analysis, field_rotation_from_cd};
pub use config::{PenaltyScales, QualityWeights, SequenceAnalyzerConfig, TemporalWeights};
pub use metadata::{
    extract_light_metrics, extract_metrics_from_metadata, instrument_of, instruments_differ,
};
pub use psf_stacking::stacking::StarSource;
pub use stars::{choose_star_source, ComparedOn, FrameStars, StarMeasure, CORROBORATING_STARS};
pub use target_context::cataloged_extended_emission_objects;

/// Issue categories for quality problems detected in image sequences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum IssueCategory {
    LikelyClouds,
    PossibleObstruction,
    FocusDrift,
    TrackingError,
    WindShake,
    SkyBrightening,
    OffTarget,
    /// The whole segment is consistently displaced from the intended target.
    /// Likely deliberate framing: surfaced as a warning, never auto-rejected.
    StableOffset,
    PointingJump,
    PointingDrift,
    /// The solved field rotation departs from the rest of its framing
    /// segment by more than the tolerance. A meridian flip is not skew: the
    /// comparison is modulo a half turn, which stacking already absorbs.
    RotationSkew,
    PlateSolveFailed,
    /// A linear pixel trail aligns with a predicted satellite crossing.
    /// The pixels confirm the trail, while the orbital identity remains a
    /// candidate association.
    #[serde(rename = "satellite_trail_risk", alias = "satellite_trail_detected")]
    SatelliteTrailDetected,
    /// A star measurement ran on this frame and found nothing. Zero stars
    /// in a light frame is absolute pixel evidence of a ruined exposure
    /// (clouds, trailing, an obstructed aperture), so the score is capped
    /// even when the frame has no sequence peers to compare against.
    NoStarsDetected,
    /// Measured HFR exceeded the operator's absolute reject limit.
    HfrAboveLimit,
    /// Stars far softer than this target's best in the same filter, judged
    /// across every night rather than against the frame's own session, so a
    /// whole night of bad seeing or lost focus scores low too.
    SoftStars,
    /// Measured star count fell below the operator's absolute reject limit.
    StarCountBelowLimit,
    /// The sensor ran far warmer than the rest of its session, or far above
    /// its set point: the cooler dropped out. Dark current and hot pixels
    /// climb steeply with temperature, and no dark shot at the set point
    /// removes them, so the frame is condemned on its own evidence.
    SensorTemperature,
    UnknownDegradation,
}

/// Per-image metric scores. One means the value is within the comparison's
/// normal band; zero means it reached that metric's severe-deviation bound.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct NormalizedMetrics {
    pub star_count: Option<f64>,
    pub hfr: Option<f64>,
    pub eccentricity: Option<f64>,
    pub snr: Option<f64>,
    pub background: Option<f64>,
    /// Spatial star coverage: 1.0 = stars across the whole frame, 0.0 = half
    /// or more of the frame's grid cells without stars. Unlike the other
    /// metrics this is an absolute mapping, not sequence-relative: a dead
    /// cell fraction is already dimensionless and comparable across setups.
    #[serde(default)]
    pub spatial_coverage: Option<f64>,
    /// Photometric transparency mapped to 0..1 (1.0 at nominal flux, 0.0 at
    /// <= 60% of reference flux). Absolute mapping like spatial_coverage.
    #[serde(default)]
    pub transparency: Option<f64>,
    /// Absolute pointing quality from a pixel-derived plate solution.
    #[serde(default)]
    pub pointing: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct PointingQuality {
    pub pixel_solved: bool,
    pub solve_failed: bool,
    pub image_quality_evidence: bool,
    /// True when offsets use an authoritative intended target. False means
    /// they use the sequence's first solved center for relative motion only.
    pub expected_target: bool,
    #[serde(default)]
    pub flags: Vec<IssueCategory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub east_offset_arcsec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub north_offset_arcsec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub separation_arcsec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub field_fraction_offset: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_offset_arcsec: Option<f64>,
    /// Residual from the segment's own robust center as a fraction of the
    /// short field axis. For stable-offset segments this, not the absolute
    /// target offset, is what pointing scoring uses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_field_fraction: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub drift_rate_arcsec_per_hour: Option<f64>,
    /// Direction of celestial north from image up, degrees, positive toward
    /// image right, from the fresh solve's CD matrix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub field_rotation_deg: Option<f64>,
    /// East and west swap sides compared with the sky.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub field_mirrored: Option<bool>,
    /// This frame's rotation against the robust rotation of its framing
    /// segment, modulo a half turn, in (-90, 90] degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rotation_skew_deg: Option<f64>,
    /// The rotation the scheduler planned for the target, as recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub planned_rotation_deg: Option<f64>,
    /// Solved minus planned rotation, modulo a half turn so a meridian flip
    /// matches the plan, sign-corrected for a mirrored field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub planned_rotation_offset_deg: Option<f64>,
    /// The solved rotation sits more than `PLANNED_ROTATION_MIN_DEG` from
    /// the planned rotation, so the frame is flagged Rotation skew.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<_>")]
    pub rotation_off_plan: bool,
    /// Set when the field turned away from the target's usual framing while
    /// the rotator reported no matching turn: how far the solved rotation
    /// sits from the reported angle beyond this rig's usual offset, modulo a
    /// half turn. A slip, a lost sync, or a camera turned by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rotator_skew_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub matched_stars: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rms_arcsec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AstrometryFrameMetrics {
    pub pixel_solved: bool,
    pub solve_failed: bool,
    pub image_quality_evidence: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solved_center_ra_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solved_center_dec_deg: Option<f64>,
    /// Pixel scale and image dimensions on the solved grid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solved_geometry: Option<(f64, u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub east_offset_arcsec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub north_offset_arcsec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separation_arcsec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_in_frame: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_short_axis_arcsec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_stars: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rms_arcsec: Option<f64>,
    /// Direction of celestial north from image up, degrees, positive toward
    /// image right; from the solve's CD matrix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_rotation_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_mirrored: Option<bool>,
    /// The rotation the scheduler planned for the target, when it recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_rotation_deg: Option<f64>,
    /// The sky angle the rotator reported for this frame (N.I.N.A.'s
    /// `RotatorPosition`), when the rig has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotator_position_deg: Option<f64>,
    /// Large cataloged emission regions projected through this frame's fresh
    /// pixel-derived solution. These are context for background screening,
    /// not proof that the emission is visible in the pixels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cataloged_extended_emission: Vec<CatalogedExtendedEmission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Solver-projected catalog context that may explain persistent background
/// structure. Coordinates and axes use image pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogedExtendedEmission {
    pub name: String,
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub semi_major_px: f64,
    pub semi_minor_px: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
pub struct SatelliteFrameMetrics {
    pub predicted_tracks: usize,
    pub potentially_bright_count: usize,
    pub high_risk_count: usize,
    pub maximum_bright_trail_risk: f64,
    #[serde(default)]
    pub pixel_alignment_attempted: bool,
    #[serde(default)]
    pub pixel_aligned_count: usize,
    #[serde(default)]
    pub pixel_aligned_high_risk_count: usize,
    pub reject_recommended: bool,
    pub association: String,
}

impl From<&crate::satellites::SatelliteAnalysis> for SatelliteFrameMetrics {
    fn from(analysis: &crate::satellites::SatelliteAnalysis) -> Self {
        Self {
            predicted_tracks: analysis.risk.track_count,
            potentially_bright_count: analysis.risk.potentially_bright_count,
            high_risk_count: analysis.risk.high_risk_count,
            maximum_bright_trail_risk: analysis.risk.maximum_bright_trail_risk,
            pixel_alignment_attempted: analysis.risk.pixel_alignment_attempted,
            pixel_aligned_count: analysis.risk.pixel_aligned_count,
            pixel_aligned_high_risk_count: analysis.risk.pixel_aligned_high_risk_count,
            reject_recommended: analysis.risk.reject_recommended,
            association: analysis.association.clone(),
        }
    }
}

/// Quality analysis result for a single image within its sequence context.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct ImageQualityResult {
    pub image_id: ImageId,
    pub quality_score: f64,
    pub temporal_anomaly_score: f64,
    pub category: Option<IssueCategory>,
    #[serde(default)]
    pub flags: Vec<IssueCategory>,
    pub normalized_metrics: NormalizedMetrics,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pointing: Option<PointingQuality>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub satellite: Option<SatelliteFrameMetrics>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub regrade_reason: Option<String>,
    /// Measured image regions that support a localized quality finding. The
    /// UI may draw these cells over the image; global findings leave it empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub spatial_overlay: Option<QualityRegionOverlay>,
    /// The frame's star count and HFR from each source, and which one
    /// scoring used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stars: Option<FrameStars>,
    pub details: Option<String>,
}

/// Per-cell evidence that can be drawn over an image. Every mask is
/// row-major and has `grid_cols * grid_rows` entries.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
pub struct QualityRegionOverlay {
    pub grid_cols: usize,
    pub grid_rows: usize,
    pub image_width: usize,
    pub image_height: usize,
    pub low_star_cells: Vec<bool>,
    pub extinction_cells: Vec<bool>,
    pub star_loss_cells: Vec<bool>,
    pub background_rise_cells: Vec<bool>,
    pub background_fall_cells: Vec<bool>,
    pub glow_cells: Vec<bool>,
}

/// Raw localized evidence retained while the sequence classifier runs. This
/// stays out of the API until the classifier confirms that it supports the
/// reported issue.
#[derive(Debug, Clone, Default)]
pub struct QualityRegionEvidence {
    pub grid_cols: usize,
    pub grid_rows: usize,
    pub image_width: usize,
    pub image_height: usize,
    pub low_star_cells: Vec<bool>,
    pub extinction_cells: Vec<bool>,
    pub star_loss_cells: Vec<bool>,
    pub background_rise_cells: Vec<bool>,
    pub background_fall_cells: Vec<bool>,
    pub glow_cells: Vec<bool>,
}

impl QualityRegionEvidence {
    pub fn from_scan(
        grid: (usize, usize),
        image_size: (usize, usize),
        low_star_cells: &[bool],
        glow_cells: &[bool],
        signal: &crate::photometry::FrameSignals,
        local_extinction_ratio: f64,
    ) -> Self {
        let (grid_cols, grid_rows) = grid;
        let (image_width, image_height) = image_size;
        let cells = grid_cols.saturating_mul(grid_rows);
        let checked_mask = |values: &[bool]| {
            if values.len() == cells {
                values.to_vec()
            } else {
                vec![false; cells]
            }
        };
        let extinction_cells = if signal.cell_relative_ratios.len() == cells {
            signal
                .cell_relative_ratios
                .iter()
                .map(|ratio| ratio.is_some_and(|value| value < local_extinction_ratio))
                .collect()
        } else {
            vec![false; cells]
        };

        Self {
            grid_cols,
            grid_rows,
            image_width,
            image_height,
            low_star_cells: checked_mask(low_star_cells),
            extinction_cells,
            star_loss_cells: checked_mask(&signal.star_drop_cells),
            background_rise_cells: checked_mask(&signal.bg_rise_cells),
            background_fall_cells: checked_mask(&signal.bg_fall_cells),
            glow_cells: checked_mask(glow_cells),
        }
    }
}

/// Reference values representing the best metrics observed in a sequence.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct ReferenceValues {
    pub best_star_count: Option<f64>,
    pub best_hfr: Option<f64>,
    pub best_eccentricity: Option<f64>,
    pub best_snr: Option<f64>,
    pub best_background: Option<f64>,
}

/// Summary statistics for a scored sequence.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct SequenceSummary {
    pub excellent_count: usize,
    pub good_count: usize,
    pub fair_count: usize,
    pub poor_count: usize,
    pub bad_count: usize,
    pub cloud_events_detected: usize,
    pub focus_drift_detected: bool,
    pub tracking_issues_detected: bool,
    #[serde(default)]
    pub out_of_target_count: usize,
    #[serde(default)]
    pub plate_solve_failed_count: usize,
    /// Frames whose solved field rotation departs from their framing segment.
    #[serde(default)]
    pub rotation_skew_count: usize,
    #[serde(
        default,
        rename = "satellite_risk_count",
        alias = "satellite_trail_count"
    )]
    pub satellite_trail_count: usize,
}

/// A scored capture sequence or target/filter stack-candidate rollup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoredSequence {
    pub target_id: TargetId,
    pub target_name: String,
    pub filter_name: String,
    pub session_start: Option<i64>,
    pub session_end: Option<i64>,
    pub image_count: usize,
    pub reference_values: ReferenceValues,
    pub images: Vec<ImageQualityResult>,
    pub summary: SequenceSummary,
}

/// A target/filter comparison containing only capture-profile groups with
/// enough frames to support a relative score.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetFilterRollup {
    pub sequence: ScoredSequence,
    pub unavailable_image_count: usize,
}

/// Whether a frame's measurements come from the camera's pixels or from a
/// calibrated copy (bias and dark removed, flat divided). Background, flux
/// and star counts differ between the two for the same sky, so frames are
/// compared only with frames of the same domain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PixelDomain {
    #[default]
    Raw,
    Calibrated,
}

/// Raw metric values extracted from an image's metadata for analysis.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageMetrics {
    pub image_id: ImageId,
    /// Which pixels the measurements came from. Sessions and the target
    /// rollup never mix the two.
    #[serde(default)]
    pub pixel_domain: PixelDomain,
    pub timestamp: Option<i64>,
    #[serde(default)]
    pub session_id: Option<String>,
    /// Stable capture settings that must remain comparable within one scored
    /// sequence. Missing profiles do not force a split for older catalogs.
    #[serde(default)]
    pub capture_profile: Option<String>,
    /// The rig the frame was captured with: its Target Scheduler profile
    /// ([`instrument_of`]). Where a target and filter hold two or more, each
    /// forms its own sessions, so two rigs merged into one catalog, shooting
    /// the same target on the same night, are never scored against each
    /// other ([`settle_instruments`]).
    #[serde(default)]
    pub instrument: Option<String>,
    /// Stars and HFR the sequence scores: the capture software's until
    /// [`choose_star_source`] picks one source for the whole set.
    pub star_count: Option<f64>,
    pub hfr: Option<f64>,
    /// The quality scan's measurement, when a current scan ran, kept apart
    /// from the capture software's: the two count on different scales, so a
    /// set must not compare a frame measured one way against one measured
    /// the other. A count of `None` is a scan that failed.
    #[serde(default)]
    pub scan_stars: Option<StarMeasure>,
    /// The frame's own measurement, for absolute limits and the zero-star
    /// cap, which judge each frame alone: each value from the preferred
    /// source when it has one, else from the other. Set by
    /// [`choose_star_source`].
    #[serde(default)]
    pub own_stars: Option<StarMeasure>,
    /// Both sources' values and which one each check used, for display.
    /// Set by [`choose_star_source`].
    #[serde(default)]
    pub stars: Option<FrameStars>,
    /// HocusFocus's count and HFR, when the scan's N.I.N.A. Fast found no
    /// stars and HocusFocus found some. The count scores in `scan_stars`;
    /// the HFR is on HocusFocus's scale, so it is shown, not scored.
    #[serde(default)]
    pub fallback_stars: Option<StarMeasure>,
    pub eccentricity: Option<f64>,
    pub snr: Option<f64>,
    pub background: Option<f64>,
    /// Sensor temperature the camera reported for this exposure, in Celsius.
    #[serde(default)]
    pub camera_temp: Option<f64>,
    /// Cooler set point the camera was asked to hold, in Celsius.
    #[serde(default)]
    pub camera_target_temp: Option<f64>,
    /// Fraction of frame grid cells with collapsed star density
    /// (see `spatial_analysis::SpatialMetrics::star_dead_cell_fraction`).
    /// Detects partial occlusion (trees, dome, stray light) that global star
    /// counts miss.
    #[serde(default)]
    pub dead_cell_fraction: Option<f64>,
    /// Relative spread of per-cell background medians
    /// (see `spatial_analysis::SpatialMetrics::bg_cell_spread`). Detects
    /// stray-light gradients, often before any stars are lost.
    #[serde(default)]
    pub bg_cell_spread: Option<f64>,
    /// Median flux ratio of matched stars vs the sequence reference
    /// (photometry module): 1.0 nominal, 0.7 = whole frame ~0.4 mag dimmer.
    /// Detects thin uniform cloud long before stars are lost.
    #[serde(default)]
    pub transparency: Option<f64>,
    /// Fraction of grid cells with localized extinction (cell flux ratio
    /// well below the frame's global transparency): a small cloud.
    #[serde(default)]
    pub extinction_cell_fraction: Option<f64>,
    /// Fraction of cells with a hard transient drop in their share of the
    /// frame's stars vs their own temporal baseline (small opaque cloud).
    #[serde(default)]
    pub star_cell_drop_fraction: Option<f64>,
    /// Fraction of cells with a transient, gradient-detrended background
    /// rise vs their own temporal baseline (errant light).
    #[serde(default)]
    pub bg_cell_rise_fraction: Option<f64>,
    /// Fraction of cells with a transient, gradient-detrended background
    /// FALL vs their own temporal baseline: a dark occluder or cloud shadow
    /// blocking skyglow (affected regions read darker, not milky).
    #[serde(default)]
    pub bg_cell_fall_fraction: Option<f64>,
    /// Largest positive within-frame deviation above the frame's own robust
    /// plane model (fraction of sky). Catches STATIC localized glow - haze
    /// or a lit occluder edge present from a sequence's first frame - which
    /// temporal baselines can never see.
    #[serde(default)]
    pub bg_glow_max: Option<f64>,
    /// Pixel-derived astrometry merged from PSF Guard's astrometry cache.
    #[serde(default)]
    pub astrometry: Option<AstrometryFrameMetrics>,
    /// Cached orbital prediction for this exact source file and WCS.
    #[serde(default)]
    pub satellite: Option<SatelliteFrameMetrics>,
    /// Per-cell scan evidence used to build an optional UI overlay after the
    /// classifier has chosen a localized issue.
    #[serde(skip)]
    pub spatial_evidence: Option<QualityRegionEvidence>,
}

#[cfg(test)]
mod tests;
