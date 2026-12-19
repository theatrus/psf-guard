//! The sequence analyzer: splitting a target's frames into sequences,
//! scoring each, and summarizing the result.

use super::config::{PenaltyScales, SequenceAnalyzerConfig};
use super::limits::{absolute_cap_for, apply_soft_stars, apply_zero_star_cap};
use super::metadata::settle_instruments;
use super::pointing::{apply_pointing_score, pointing_normalized};
use super::scoring::{
    apply_satellite_score, best_value, relative_score_explanation, score_relative_higher_better,
    score_relative_lower_better, score_unpenalized, weighted_sum_available, ScoreScope,
    BACKGROUND_TOLERANCE, ECCENTRICITY_TOLERANCE, HFR_TOLERANCE, SNR_TOLERANCE,
    STAR_COUNT_TOLERANCE,
};
use super::stars::{
    choose_star_source, note_fallback_stars, split_by_instrument, split_by_pixel_domain,
};
use super::target_context::TargetContext;
use super::{
    ImageMetrics, ImageQualityResult, IssueCategory, NormalizedMetrics, PixelDomain,
    ReferenceValues, ScoredSequence, SequenceSummary, TargetFilterRollup,
};
use std::collections::HashMap;

/// Analyzer that scores image quality within acquisition sequences.
pub struct SequenceAnalyzer {
    pub(super) config: SequenceAnalyzerConfig,
}

impl SequenceAnalyzer {
    pub fn new(config: SequenceAnalyzerConfig) -> Self {
        Self {
            config: config.normalized(),
        }
    }

    /// Analyze a set of images, grouping them into sequences and scoring each.
    /// All images should share the same target and filter.
    pub fn analyze(
        &self,
        images: &[ImageMetrics],
        target_id: psf_stacking::ids::TargetId,
        target_name: &str,
        filter_name: &str,
    ) -> Vec<ScoredSequence> {
        let images = choose_star_source(&settle_instruments(images), self.config.star_source);
        let context = TargetContext::from_images(&images, self.config.rotation_skew_tolerance_deg);
        self.analyze_in_context(&images, &context, target_id, target_name, filter_name)
    }

    fn analyze_in_context(
        &self,
        images: &[ImageMetrics],
        context: &TargetContext,
        target_id: psf_stacking::ids::TargetId,
        target_name: &str,
        filter_name: &str,
    ) -> Vec<ScoredSequence> {
        // Raw and calibrated measurements of the same sky differ in
        // background, flux and star count, so each domain forms its own
        // sessions; a calibrated frame among raw ones would read as an
        // outlier, and the other way round.
        let mut sequences: Vec<ScoredSequence> = split_by_pixel_domain(images)
            .into_iter()
            .flat_map(|domain| split_by_instrument(&domain))
            .flat_map(|frames| self.split_into_sequences(&frames))
            .map(|seq| self.score_sequence(seq, target_id, target_name, filter_name, context))
            .collect();
        sequences.sort_by_key(|sequence| sequence.session_start.unwrap_or(0));
        sequences
    }

    /// Score each capture session and the full target/filter stack candidate
    /// set. The rollup compares only matching capture profiles, then restores
    /// the issue evidence found in the time-local session analysis.
    pub fn analyze_with_target_filter_rollup(
        &self,
        images: &[ImageMetrics],
        target_id: psf_stacking::ids::TargetId,
        target_name: &str,
        filter_name: &str,
    ) -> (Vec<ScoredSequence>, Option<TargetFilterRollup>) {
        // Once for the whole target and filter, so the sessions and the
        // rollup compare the same kind of count.
        let images = &choose_star_source(&settle_instruments(images), self.config.star_source);
        let context = TargetContext::from_images(images, self.config.rotation_skew_tolerance_deg);
        let sequences =
            self.analyze_in_context(images, &context, target_id, target_name, filter_name);
        if sequences.len() < 2 {
            return (sequences, None);
        }
        let session_evidence: HashMap<psf_stacking::ids::ImageId, ImageQualityResult> = sequences
            .iter()
            .flat_map(|sequence| sequence.images.iter().cloned())
            .map(|result| (result.image_id, result))
            .collect();
        let session_by_image: HashMap<psf_stacking::ids::ImageId, usize> = sequences
            .iter()
            .enumerate()
            .flat_map(|(session_index, sequence)| {
                sequence
                    .images
                    .iter()
                    .map(move |image| (image.image_id, session_index))
            })
            .collect();

        let mut by_profile: HashMap<(PixelDomain, Option<String>), Vec<ImageMetrics>> =
            HashMap::new();
        for image in images {
            by_profile
                .entry((image.pixel_domain, image.capture_profile.clone()))
                .or_default()
                .push(image.clone());
        }

        let timestamps: HashMap<psf_stacking::ids::ImageId, i64> = images
            .iter()
            .filter_map(|image| image.timestamp.map(|timestamp| (image.image_id, timestamp)))
            .collect();
        let mut unavailable_image_count = 0;
        let mut rollup_images = Vec::new();
        for mut profile_images in by_profile.into_values() {
            let session_count = profile_images
                .iter()
                .filter_map(|image| session_by_image.get(&image.image_id))
                .collect::<std::collections::HashSet<_>>()
                .len();
            if profile_images.len() < self.config.min_sequence_length || session_count < 2 {
                unavailable_image_count += profile_images.len();
                continue;
            }
            profile_images.sort_by_key(|image| image.timestamp.unwrap_or(0));
            rollup_images.extend(
                self.score_group(
                    profile_images,
                    target_id,
                    target_name,
                    filter_name,
                    ScoreScope::TargetFilter,
                    &context,
                )
                .images,
            );
        }
        if rollup_images.is_empty() {
            return (sequences, None);
        }

        for result in &mut rollup_images {
            let Some(session) = session_evidence.get(&result.image_id) else {
                continue;
            };
            // Keep pointing in its time-local session context. Without an
            // intended target, comparing solved centers across nights would
            // turn deliberate framing changes into a stack-quality penalty.
            result.normalized_metrics.pointing = session.normalized_metrics.pointing;
            result.pointing = session.pointing.clone();
            result.quality_score = apply_pointing_score(
                self.composite_score(&result.normalized_metrics),
                result.pointing.as_ref(),
                self.config.penalty_scales.pointing,
            );
            result.category = session.category.clone();
            result.flags = session.flags.clone();
            result.satellite = session.satellite.clone();
            result.regrade_reason = session.regrade_reason.clone();
            result.quality_score = apply_satellite_score(
                result.quality_score,
                result.satellite.as_ref(),
                self.config.penalty_scales.satellite,
            );
            if session.category.is_some()
                || !session.flags.is_empty()
                || session.regrade_reason.is_some()
            {
                result.details = session.details.clone().or_else(|| result.details.clone());
            } else {
                result.details = (result.quality_score < 0.5)
                    .then(|| relative_score_explanation(result, ScoreScope::TargetFilter));
            }
        }
        // The session-evidence overwrite above recomputes quality_score from
        // the rollup's normalized metrics, which would silently undo the
        // absolute caps (zero stars, operator reject limits). Their flags
        // survive — copied session evidence for scored frames, the rollup's
        // own scoring pass otherwise — so re-clamp from the flags rather
        // than keeping a second per-cap re-derivation in sync here.
        for result in &mut rollup_images {
            for flag in &result.flags {
                if let Some(cap) = absolute_cap_for(flag) {
                    result.quality_score = result.quality_score.min(cap);
                }
            }
        }
        // The soft-stars cap scales with each frame's HFR, so it is applied
        // again from the measurement rather than read off its flag.
        let image_by_id: HashMap<psf_stacking::ids::ImageId, &ImageMetrics> =
            images.iter().map(|image| (image.image_id, image)).collect();
        for result in &mut rollup_images {
            if let Some(image) = image_by_id.get(&result.image_id) {
                apply_soft_stars(result, image, &context);
            }
        }

        rollup_images.sort_by_key(|result| timestamps.get(&result.image_id).copied().unwrap_or(0));

        let session_start = images.iter().filter_map(|image| image.timestamp).min();
        let session_end = images.iter().filter_map(|image| image.timestamp).max();
        let summary = self.build_summary(&rollup_images);
        let rollup = ScoredSequence {
            target_id,
            target_name: target_name.to_string(),
            filter_name: filter_name.to_string(),
            session_start,
            session_end,
            image_count: rollup_images.len(),
            // A target/filter rollup can contain more than one capture
            // profile, so one set of raw reference values would mislead.
            reference_values: ReferenceValues {
                best_star_count: None,
                best_hfr: None,
                best_eccentricity: None,
                best_snr: None,
                best_background: None,
            },
            images: rollup_images,
            summary,
        };

        (
            sequences,
            Some(TargetFilterRollup {
                sequence: rollup,
                unavailable_image_count,
            }),
        )
    }

    /// Split a time-ordered list of images into contiguous sessions.
    fn split_into_sequences(&self, images: &[ImageMetrics]) -> Vec<Vec<ImageMetrics>> {
        if images.is_empty() {
            return vec![];
        }

        let mut sorted: Vec<ImageMetrics> = images.to_vec();
        sorted.sort_by_key(|img| img.timestamp.unwrap_or(0));

        let gap_seconds = (self.config.session_gap_minutes * 60) as i64;
        let mut sequences: Vec<Vec<ImageMetrics>> = Vec::new();
        let mut current_seq: Vec<ImageMetrics> = vec![sorted[0].clone()];
        let mut current_session_id = sorted[0].session_id.clone();
        let mut current_capture_profile = sorted[0].capture_profile.clone();

        for img in sorted.iter().skip(1) {
            let prev_ts = current_seq
                .last()
                .and_then(|prev| prev.timestamp)
                .unwrap_or(0);
            let curr_ts = img.timestamp.unwrap_or(0);

            let explicit_session_changed = current_session_id
                .as_ref()
                .zip(img.session_id.as_ref())
                .is_some_and(|(left, right)| left != right);
            let capture_profile_changed = current_capture_profile
                .as_ref()
                .zip(img.capture_profile.as_ref())
                .is_some_and(|(left, right)| left != right);
            if explicit_session_changed
                || capture_profile_changed
                || curr_ts - prev_ts > gap_seconds
            {
                sequences.push(std::mem::take(&mut current_seq));
                current_session_id = img.session_id.clone();
                current_capture_profile = img.capture_profile.clone();
            } else {
                if img.session_id.is_some() {
                    current_session_id = img.session_id.clone();
                }
                if img.capture_profile.is_some() {
                    current_capture_profile = img.capture_profile.clone();
                }
            }
            current_seq.push(img.clone());
        }
        if !current_seq.is_empty() {
            sequences.push(current_seq);
        }

        sequences
    }

    /// Score a single sequence of images.
    fn score_sequence(
        &self,
        images: Vec<ImageMetrics>,
        target_id: psf_stacking::ids::TargetId,
        target_name: &str,
        filter_name: &str,
        context: &TargetContext,
    ) -> ScoredSequence {
        self.score_group(
            images,
            target_id,
            target_name,
            filter_name,
            ScoreScope::CaptureSequence,
            context,
        )
    }

    fn score_group(
        &self,
        images: Vec<ImageMetrics>,
        target_id: psf_stacking::ids::TargetId,
        target_name: &str,
        filter_name: &str,
        scope: ScoreScope,
        context: &TargetContext,
    ) -> ScoredSequence {
        let image_count = images.len();
        let cataloged_extended_emission = images.iter().any(|image| {
            image.astrometry.as_ref().is_some_and(|astrometry| {
                astrometry.pixel_solved && !astrometry.cataloged_extended_emission.is_empty()
            })
        });

        let session_start = images.first().and_then(|i| i.timestamp);
        let session_end = images.last().and_then(|i| i.timestamp);
        let pointing_quality = if scope == ScoreScope::CaptureSequence {
            self.analyze_pointing(&images, context)
        } else {
            // The rollup reuses each session's pointing result below. Besides
            // preserving framing context, this avoids a second cross-night
            // solved-center clustering pass.
            vec![None; image_count]
        };

        // If sequence is too short, return with score 1.0 for all images
        if image_count < self.config.min_sequence_length {
            let mut results: Vec<ImageQualityResult> = images
                .iter()
                .enumerate()
                .map(|(idx, img)| ImageQualityResult {
                    image_id: img.image_id,
                    quality_score: apply_pointing_score(
                        1.0,
                        pointing_quality[idx].as_ref(),
                        self.config.penalty_scales.pointing,
                    ),
                    temporal_anomaly_score: 0.0,
                    category: None,
                    flags: Vec::new(),
                    normalized_metrics: NormalizedMetrics {
                        star_count: img.star_count.map(|_| 1.0),
                        hfr: img.hfr.map(|_| 1.0),
                        eccentricity: img.eccentricity.map(|_| 1.0),
                        snr: img.snr.map(|_| 1.0),
                        background: if cataloged_extended_emission {
                            None
                        } else {
                            img.background.map(|_| 1.0)
                        },
                        spatial_coverage: img.dead_cell_fraction.map(|dead| {
                            1.0 - (dead / self.config.dead_cell_abs_threshold).clamp(0.0, 1.0)
                        }),
                        transparency: img
                            .transparency
                            .map(|value| ((value - 0.6) / 0.4).clamp(0.0, 1.0)),
                        pointing: pointing_quality[idx].as_ref().and_then(pointing_normalized),
                    },
                    pointing: pointing_quality[idx].clone(),
                    satellite: img.satellite.clone(),
                    regrade_reason: None,
                    spatial_overlay: None,
                    stars: img.stars,
                    details: None,
                })
                .collect();
            self.merge_pointing_issues(&mut results);
            self.merge_satellite_issues(&mut results, &images);
            apply_zero_star_cap(&mut results, &images);
            self.apply_absolute_metric_limits(&mut results, &images);
            for (result, image) in results.iter_mut().zip(&images) {
                apply_soft_stars(result, image, context);
                note_fallback_stars(result, image);
            }
            let summary = self.build_summary(&results);

            return ScoredSequence {
                target_id,
                target_name: target_name.to_string(),
                filter_name: filter_name.to_string(),
                session_start,
                session_end,
                image_count,
                reference_values: ReferenceValues {
                    best_star_count: None,
                    best_hfr: None,
                    best_eccentricity: None,
                    best_snr: None,
                    best_background: None,
                },
                images: results,
                summary,
            };
        }

        // Normalize each metric
        // Catalog metrics are relative to a robust good reference, but normal
        // session jitter receives no penalty. The former percentile stretch
        // always forced the weakest frame toward zero even when every frame
        // was sound.
        // The operator's star-loss and HFR-rise scales narrow or widen
        // those bands; at 0 every reading scores as good as the reference.
        let star_counts = images.iter().map(|i| i.star_count).collect::<Vec<_>>();
        let norm_stars = match PenaltyScales::scale_tolerance(
            self.config.penalty_scales.star_loss,
            STAR_COUNT_TOLERANCE,
        ) {
            Some(tolerance) => score_relative_higher_better(&star_counts, tolerance),
            None => score_unpenalized(&star_counts),
        };
        let hfrs = images.iter().map(|i| i.hfr).collect::<Vec<_>>();
        let norm_hfr = match PenaltyScales::scale_tolerance(
            self.config.penalty_scales.hfr_rise,
            HFR_TOLERANCE,
        ) {
            Some(tolerance) => score_relative_lower_better(&hfrs, tolerance),
            None => score_unpenalized(&hfrs),
        };
        let norm_ecc = score_relative_lower_better(
            &images.iter().map(|i| i.eccentricity).collect::<Vec<_>>(),
            ECCENTRICITY_TOLERANCE,
        );
        let norm_snr = score_relative_higher_better(
            &images.iter().map(|i| i.snr).collect::<Vec<_>>(),
            SNR_TOLERANCE,
        );
        // In a solved field that contains large cataloged emission, lower sky
        // values are not necessarily better: the darker frame may have lost
        // signal. Leave raw background out and let matched-star transparency
        // and the other pixel signals judge those frames.
        let norm_bg = if cataloged_extended_emission {
            vec![None; image_count]
        } else {
            score_relative_lower_better(
                &images.iter().map(|i| i.background).collect::<Vec<_>>(),
                BACKGROUND_TOLERANCE,
            )
        };
        // Spatial coverage uses an absolute mapping instead of the
        // sequence-relative percentile normalization: dead_cell_fraction is
        // already a dimensionless fraction of the frame, and relative
        // normalization would blow tiny variations on an all-clean sequence
        // up to the full 0..1 range.
        let norm_spatial: Vec<Option<f64>> = images
            .iter()
            .map(|i| {
                i.dead_cell_fraction
                    .map(|dead| 1.0 - (dead / self.config.dead_cell_abs_threshold).clamp(0.0, 1.0))
            })
            .collect();
        // Transparency is already sequence-relative (flux ratio vs the
        // sequence reference), so map it absolutely: nominal (>= 1.0) -> 1.0,
        // 40% flux loss or worse -> 0.0.
        let norm_transparency: Vec<Option<f64>> = images
            .iter()
            .map(|i| i.transparency.map(|t| ((t - 0.6) / 0.4).clamp(0.0, 1.0)))
            .collect();
        let norm_pointing: Vec<Option<f64>> = pointing_quality
            .iter()
            .map(|quality| quality.as_ref().and_then(pointing_normalized))
            .collect();

        // Compute EWMA temporal deviation scores
        let temporal_scores = if scope == ScoreScope::CaptureSequence {
            self.compute_temporal_scores(&images)
        } else {
            vec![0.0; image_count]
        };

        // Compute composite quality scores
        let mut results: Vec<ImageQualityResult> = Vec::with_capacity(image_count);

        for i in 0..image_count {
            let ns = norm_stars[i];
            let nh = norm_hfr[i];
            let ne = norm_ecc[i];
            let nsn = norm_snr[i];
            let nb = norm_bg[i];
            let nsp = norm_spatial[i];
            let ntr = norm_transparency[i];
            let npt = norm_pointing[i];

            let normalized_metrics = NormalizedMetrics {
                star_count: ns,
                hfr: nh,
                eccentricity: ne,
                snr: nsn,
                background: nb,
                spatial_coverage: nsp,
                transparency: ntr,
                pointing: npt,
            };
            let quality_score = self.composite_score(&normalized_metrics);

            // Apply temporal penalty, scaled by the operator's preference:
            // the factor 1 − hit·scale multiplies the score, so ordering is
            // preserved at every scale.
            let temporal = temporal_scores[i];
            let penalty =
                PenaltyScales::scale_factor(self.config.penalty_scales.temporal, temporal.min(0.5));
            let final_score = apply_pointing_score(
                (quality_score * penalty).clamp(0.0, 1.0),
                pointing_quality[i].as_ref(),
                self.config.penalty_scales.pointing,
            );

            results.push(ImageQualityResult {
                image_id: images[i].image_id,
                quality_score: final_score,
                temporal_anomaly_score: temporal,
                category: None, // Classified below
                flags: Vec::new(),
                normalized_metrics,
                pointing: pointing_quality[i].clone(),
                satellite: images[i].satellite.clone(),
                regrade_reason: None,
                spatial_overlay: None,
                stars: images[i].stars,
                details: None,
            });
        }

        if scope == ScoreScope::CaptureSequence {
            self.classify_issues(&mut results, &images);
            self.merge_pointing_issues(&mut results);
            self.merge_satellite_issues(&mut results, &images);
        } else {
            for result in &mut results {
                if result.quality_score < 0.5 {
                    result.details = Some(relative_score_explanation(result, scope));
                }
            }
        }

        apply_zero_star_cap(&mut results, &images);
        self.apply_absolute_metric_limits(&mut results, &images);
        for (result, image) in results.iter_mut().zip(&images) {
            apply_soft_stars(result, image, context);
            note_fallback_stars(result, image);
        }

        // Build reference values
        let reference_values = ReferenceValues {
            best_star_count: best_value(&images, |i| i.star_count, true),
            best_hfr: best_value(&images, |i| i.hfr, false),
            best_eccentricity: best_value(&images, |i| i.eccentricity, false),
            best_snr: best_value(&images, |i| i.snr, true),
            best_background: if cataloged_extended_emission {
                None
            } else {
                best_value(&images, |i| i.background, false)
            },
        };

        // Build summary
        let summary = self.build_summary(&results);

        ScoredSequence {
            target_id,
            target_name: target_name.to_string(),
            filter_name: filter_name.to_string(),
            session_start,
            session_end,
            image_count,
            reference_values,
            images: results,
            summary,
        }
    }

    fn composite_score(&self, metrics: &NormalizedMetrics) -> f64 {
        let weights = &self.config.quality_weights;
        let (score, total_weight) = weighted_sum_available(&[
            (metrics.star_count, weights.star_count),
            (metrics.hfr, weights.hfr),
            (metrics.eccentricity, weights.eccentricity),
            (metrics.snr, weights.snr),
            (metrics.background, weights.background),
            (metrics.spatial_coverage, weights.spatial),
            (metrics.transparency, weights.transparency),
            (metrics.pointing, weights.pointing),
        ]);
        if total_weight > 0.0 {
            score / total_weight
        } else {
            1.0
        }
    }
}

impl SequenceAnalyzer {
    /// Build summary from scored results.
    fn build_summary(&self, results: &[ImageQualityResult]) -> SequenceSummary {
        let mut summary = SequenceSummary {
            excellent_count: 0,
            good_count: 0,
            fair_count: 0,
            poor_count: 0,
            bad_count: 0,
            cloud_events_detected: 0,
            focus_drift_detected: false,
            tracking_issues_detected: false,
            out_of_target_count: 0,
            plate_solve_failed_count: 0,
            rotation_skew_count: 0,
            satellite_trail_count: 0,
        };

        for r in results {
            match r.quality_score {
                s if s >= 0.90 => summary.excellent_count += 1,
                s if s >= 0.70 => summary.good_count += 1,
                s if s >= 0.50 => summary.fair_count += 1,
                s if s >= 0.30 => summary.poor_count += 1,
                _ => summary.bad_count += 1,
            }

            if r.flags.contains(&IssueCategory::LikelyClouds) {
                summary.cloud_events_detected += 1;
            }
            if r.flags.contains(&IssueCategory::FocusDrift) {
                summary.focus_drift_detected = true;
            }
            if r.flags.iter().any(|flag| {
                matches!(
                    flag,
                    IssueCategory::TrackingError
                        | IssueCategory::PointingJump
                        | IssueCategory::PointingDrift
                )
            }) {
                summary.tracking_issues_detected = true;
            }
            if r.flags.contains(&IssueCategory::OffTarget) {
                summary.out_of_target_count += 1;
            }
            if r.flags.contains(&IssueCategory::PlateSolveFailed) {
                summary.plate_solve_failed_count += 1;
            }
            if r.flags.contains(&IssueCategory::RotationSkew) {
                summary.rotation_skew_count += 1;
            }
            if r.flags.contains(&IssueCategory::SatelliteTrailDetected) {
                summary.satellite_trail_count += 1;
            }
        }

        summary
    }
}

#[cfg(test)]
mod tests;
