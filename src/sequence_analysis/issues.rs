//! Classifying a frame's issues: clouds, obstruction, glow, tracking and
//! satellites, from the evidence each check gathered.

use super::analyzer::SequenceAnalyzer;
use super::limits::{append_regrade_reason, prepend_detail};
use super::overlay::{
    quality_region_overlay, quality_region_overlay_with_glow_cells, unexplained_static_glow_cells,
    QualityOverlayKind,
};
use super::scoring::{apply_satellite_score, relative_score_explanation, ScoreScope};
use super::{ImageMetrics, ImageQualityResult, IssueCategory};

impl SequenceAnalyzer {
    pub(super) fn merge_satellite_issues(
        &self,
        results: &mut [ImageQualityResult],
        images: &[ImageMetrics],
    ) {
        for (result, image) in results.iter_mut().zip(images) {
            let Some(satellite) = image.satellite.as_ref() else {
                continue;
            };
            // Orbital geometry alone is not image-quality evidence. Keep
            // prediction-only results in the satellite panel, but do not turn
            // them into a warning or score penalty.
            if satellite.pixel_aligned_count == 0 {
                continue;
            }
            if !result
                .flags
                .contains(&IssueCategory::SatelliteTrailDetected)
            {
                result.flags.push(IssueCategory::SatelliteTrailDetected);
            }
            result
                .category
                .get_or_insert(IssueCategory::SatelliteTrailDetected);

            let pixel_evidence = format!(
                "Pixel corridor alignment found {} matching trail(s), including {} high-risk candidate(s).",
                satellite.pixel_aligned_count, satellite.pixel_aligned_high_risk_count
            );
            let detail = format!(
                "Predicted satellite crossing: {} track(s), {} potentially bright, {} high risk; maximum heuristic risk {:.2}. {}",
                satellite.predicted_tracks,
                satellite.potentially_bright_count,
                satellite.high_risk_count,
                satellite.maximum_bright_trail_risk,
                pixel_evidence,
            );
            prepend_detail(&mut result.details, &detail);

            result.quality_score = apply_satellite_score(
                result.quality_score,
                Some(satellite),
                self.config.penalty_scales.satellite,
            );
            // A satellite scale of zero means "ignore this evidence": the
            // score is untouched above, and the rejection recommendation
            // must not survive either — the recommended-selection preset,
            // stack exclusion, and CLI regrade all key off regrade_reason,
            // and recommending rejection on ignored evidence would mass-
            // reject frames the operator asked to stop penalizing. Flags
            // and details stay: the trail remains a fact worth showing.
            let evidence_ignored = self.config.penalty_scales.satellite == 0.0;
            if satellite.reject_recommended
                && satellite.pixel_aligned_high_risk_count > 0
                && !evidence_ignored
            {
                let reason = format!(
                    "[Auto] Pixel-aligned bright satellite trail - {} high-risk candidate(s), risk {:.2}; verify overlay",
                    satellite.pixel_aligned_high_risk_count,
                    satellite.maximum_bright_trail_risk,
                );
                append_regrade_reason(&mut result.regrade_reason, reason);
            }
        }
    }
}

impl SequenceAnalyzer {
    /// Classify issues for each image based on metric deviations.
    pub(super) fn classify_issues(
        &self,
        results: &mut [ImageQualityResult],
        images: &[ImageMetrics],
    ) {
        let n = images.len();
        if n < 2 {
            return;
        }

        // Frames already flagged as temporally anomalous are excluded from
        // local baselines so that a long-running problem does not become its
        // own reference.
        let anomalous: Vec<bool> = results
            .iter()
            .map(|r| r.temporal_anomaly_score > self.config.baseline_freeze_threshold)
            .collect();

        // Per-frame dead-cell rise, precomputed so each frame can check its
        // neighbors for corroboration.
        let dead_rises: Vec<f64> = (0..n)
            .map(|i| self.compute_additive_rise(images, &anomalous, i, |m| m.dead_cell_fraction))
            .collect();

        #[allow(clippy::needless_range_loop)]
        for i in 0..n {
            // Spatial occlusion signals: checked even for frames whose
            // composite score is still good, because a subtle occlusion
            // (10-20% of the frame) barely moves the global metrics.
            let dead_abs = images[i].dead_cell_fraction.unwrap_or(0.0);
            let dead_rise = dead_rises[i];
            // A rise-based occlusion call needs corroboration from an
            // adjacent frame: real occluders (trees, dome) persist across
            // frames, while a single-frame blip (wind gust, passing wisp)
            // must not reject an otherwise excellent frame.
            let neighbor_elevated = (i > 0
                && dead_rises[i - 1] > self.config.dead_cell_rise_threshold * 0.5)
                || (i + 1 < n && dead_rises[i + 1] > self.config.dead_cell_rise_threshold * 0.5);
            let occluded = dead_abs > self.config.dead_cell_abs_threshold
                || (dead_rise > self.config.dead_cell_rise_threshold && neighbor_elevated);

            let bg_spread_rise =
                self.compute_additive_rise(images, &anomalous, i, |m| m.bg_cell_spread);
            let stray_gradient = bg_spread_rise > self.config.bg_spread_rise_threshold;

            // Photometric small-transient signals. These are already
            // sequence-relative and rest on multi-star evidence, so no
            // neighbor corroboration is needed (small clouds are often
            // single-frame events - they move).
            let extinction = images[i].extinction_cell_fraction.unwrap_or(0.0);
            let star_cell_drop = images[i].star_cell_drop_fraction.unwrap_or(0.0);
            // A transient localized background FALL (dark occluder / cloud
            // shadow) corroborates weaker star-based evidence: with a dark
            // patch present, half-threshold extinction or star loss is
            // enough.
            let dark_patch = images[i].bg_cell_fall_fraction.unwrap_or(0.0)
                > self.config.bg_rise_cells_threshold;
            let small_cloud = extinction > self.config.extinction_cells_threshold
                || star_cell_drop > self.config.star_drop_cells_threshold
                || (dark_patch
                    && (extinction > self.config.extinction_cells_threshold * 0.5
                        || star_cell_drop > self.config.star_drop_cells_threshold * 0.5));
            let veiled = images[i]
                .transparency
                .is_some_and(|t| t < self.config.transparency_threshold);
            let bg_cell_rise = images[i].bg_cell_rise_fraction.unwrap_or(0.0);
            let errant_light = bg_cell_rise > self.config.bg_rise_cells_threshold;
            // Static glow is invisible to every temporal detector when the
            // haze is present from the sequence's first frame. A fresh solve
            // may explain some cells as large cataloged emission; any bright
            // cell outside those regions still keeps the finding.
            let unexplained_glow_cells = unexplained_static_glow_cells(&images[i]);
            let static_glow = images[i].bg_glow_max.unwrap_or(0.0) > self.config.bg_glow_threshold
                && unexplained_glow_cells
                    .as_ref()
                    .map(|cells| cells.iter().any(|&flagged| flagged))
                    .unwrap_or(true);

            if results[i].quality_score >= 0.7
                && !occluded
                && !stray_gradient
                && !small_cloud
                && !veiled
                && !errant_light
                && !static_glow
            {
                continue; // No classification needed for good frames
            }

            let star_drop = self.compute_fractional_drop(images, &anomalous, i, |m| m.star_count);
            let bg_rise = self.compute_fractional_rise(images, &anomalous, i, |m| m.background);
            let hfr_rise = self.compute_fractional_rise(images, &anomalous, i, |m| m.hfr);
            let ecc_rise = self.compute_fractional_rise(images, &anomalous, i, |m| m.eccentricity);

            let is_gradual_hfr = self.is_gradual_change(images, i, |m| m.hfr, 3);
            let is_gradual_bg = self.is_gradual_change(images, i, |m| m.background, 3);

            let star_stable = star_drop < self.config.star_drop_threshold;
            let bg_stable = bg_rise < self.config.bg_rise_threshold;
            let ecc_stable = ecc_rise < 0.15;

            // Only localized classifier paths expose a region overlay. A
            // whole-frame transparency loss or a global star-count drop has
            // no defensible location to draw.
            let spatial_overlay = if occluded {
                quality_region_overlay(
                    images[i].spatial_evidence.as_ref(),
                    QualityOverlayKind::Obstruction,
                )
            } else if small_cloud {
                quality_region_overlay(
                    images[i].spatial_evidence.as_ref(),
                    QualityOverlayKind::LocalExtinction,
                )
            } else if !veiled && errant_light && star_stable {
                quality_region_overlay(
                    images[i].spatial_evidence.as_ref(),
                    QualityOverlayKind::BackgroundRise,
                )
            } else if !veiled && !errant_light && static_glow && star_stable {
                quality_region_overlay_with_glow_cells(
                    images[i].spatial_evidence.as_ref(),
                    unexplained_glow_cells.as_deref(),
                )
            } else {
                None
            };

            // Classification rules. A localized dead region is checked first:
            // it is the most specific signature (clouds veil the frame
            // uniformly, occluders kill a contiguous part of it).
            let (category, details) = if occluded {
                (
                    Some(IssueCategory::PossibleObstruction),
                    Some(if dead_abs >= WHOLE_FRAME_DEAD_FRACTION {
                        // Nothing is local about a frame with no stars
                        // anywhere: name the whole-frame causes.
                        format!(
                            "{:.0}% of frame grid cells have no stars (baseline {:.0}%). The whole frame lost its stars: clouds, a closed or dewed-over aperture, or a failed measurement.",
                            dead_abs * 100.0,
                            (dead_abs - dead_rise).max(0.0) * 100.0,
                        )
                    } else {
                        format!(
                            "{:.0}% of frame grid cells have no stars (baseline {:.0}%). Localized occlusion (trees, dome, dew shield, or foreground lit by stray light).",
                            dead_abs * 100.0,
                            (dead_abs - dead_rise).max(0.0) * 100.0,
                        )
                    }),
                )
            } else if small_cloud {
                (
                    Some(IssueCategory::LikelyClouds),
                    Some(format!(
                        "Localized extinction over {:.0}% of the field (flux dip {:.0}% of cells, star loss {:.0}% of cells{}) with global transparency {:.0}%. Small cloud passing through.",
                        extinction.max(star_cell_drop) * 100.0,
                        extinction * 100.0,
                        star_cell_drop * 100.0,
                        if dark_patch {
                            ", corroborated by a localized background darkening"
                        } else {
                            ""
                        },
                        images[i].transparency.unwrap_or(1.0) * 100.0,
                    )),
                )
            } else if veiled {
                (
                    Some(IssueCategory::LikelyClouds),
                    Some(format!(
                        "Frame transparency is {:.0}% of the sequence reference (matched-star flux ratio). Thin cloud veiling the whole field.",
                        images[i].transparency.unwrap_or(0.0) * 100.0,
                    )),
                )
            } else if errant_light && star_stable {
                (
                    Some(IssueCategory::SkyBrightening),
                    Some(format!(
                        "Transient localized background rise over {:.0}% of the field that the frame's own gradient does not explain, with stable stars. Errant light (headlights, flashlight, neighbor lighting).",
                        bg_cell_rise * 100.0,
                    )),
                )
            } else if static_glow && star_stable {
                (
                    Some(IssueCategory::SkyBrightening),
                    Some(
                        if images[i].astrometry.as_ref().is_some_and(|astrometry| {
                            !astrometry.cataloged_extended_emission.is_empty()
                        }) {
                            "Static localized glow remains outside the large emission regions projected by the fresh plate solution. Haze or a lit occluder edge may affect the field."
                            .to_string()
                        } else {
                            format!(
                            "Static localized glow: a region reads {:.0}% above the frame's own gradient model in every frame of the session. Haze or a lit occluder edge at the field boundary.",
                            images[i].bg_glow_max.unwrap_or(0.0) * 100.0
                        )
                        },
                    ),
                )
            } else if stray_gradient && star_stable {
                (
                    Some(IssueCategory::SkyBrightening),
                    Some(format!(
                        "Background non-uniformity rose by {:.2} with stable star coverage. Stray light or moonlight gradient entering the optical path.",
                        bg_spread_rise
                    )),
                )
            } else if star_drop > self.config.star_drop_threshold
                && bg_rise > self.config.bg_rise_threshold
            {
                (
                    Some(IssueCategory::LikelyClouds),
                    Some(format!(
                        "Star count dropped {:.0}% from baseline while background increased {:.0}%. Pattern consistent with cloud passage.",
                        star_drop * 100.0,
                        bg_rise * 100.0
                    )),
                )
            } else if star_drop > self.config.star_drop_threshold && bg_stable {
                (
                    Some(IssueCategory::PossibleObstruction),
                    Some(format!(
                        "Star count dropped {:.0}% with stable background. Possible obstruction (tree, dome slit, dew cap).",
                        star_drop * 100.0
                    )),
                )
            } else if hfr_rise > self.config.hfr_rise_threshold && is_gradual_hfr && ecc_stable {
                (
                    Some(IssueCategory::FocusDrift),
                    Some(format!(
                        "HFR increased {:.0}% gradually over multiple frames with stable eccentricity. Consistent with focus drift.",
                        hfr_rise * 100.0
                    )),
                )
            } else if ecc_rise > 0.15 && star_stable {
                (
                    Some(IssueCategory::TrackingError),
                    Some(format!(
                        "Eccentricity increased by {:.2} with stable star count. Consistent with tracking/guiding error.",
                        ecc_rise
                    )),
                )
            } else if hfr_rise > self.config.hfr_rise_threshold
                && star_drop > self.config.star_drop_threshold
                && !ecc_stable
            {
                (
                    Some(IssueCategory::WindShake),
                    Some("HFR increased, star count dropped, and eccentricity changed. Consistent with wind shake affecting guiding and seeing.".to_string()),
                )
            } else if bg_rise > self.config.bg_rise_threshold && is_gradual_bg && star_stable {
                (
                    Some(IssueCategory::SkyBrightening),
                    Some(format!(
                        "Background increased {:.0}% gradually with stable star count. Consistent with sky brightening (dawn, moon rise).",
                        bg_rise * 100.0
                    )),
                )
            } else if results[i].quality_score < 0.5 {
                (
                    None,
                    Some(relative_score_explanation(
                        &results[i],
                        ScoreScope::CaptureSequence,
                    )),
                )
            } else {
                (None, None)
            };

            results[i].category = category;
            results[i].spatial_overlay = spatial_overlay;
            results[i].details = details;
        }
    }
}

pub(super) fn push_issue(flags: &mut Vec<IssueCategory>, issue: IssueCategory) {
    if !flags.contains(&issue) {
        flags.push(issue);
    }
}

/// Dead-cell share past which a frame lost its stars everywhere, not in
/// one part.
const WHOLE_FRAME_DEAD_FRACTION: f64 = 0.95;

#[cfg(test)]
mod tests;
