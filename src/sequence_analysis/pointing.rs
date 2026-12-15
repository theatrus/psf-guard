//! Pointing quality: where each frame's solve puts it against the target
//! and against the other frames, and the issues that follow.

use super::analyzer::SequenceAnalyzer;
use super::config::PenaltyScales;
use super::issues::push_issue;
use super::limits::prepend_detail;
use super::scoring::{median, theil_sen_slope};
use super::target_context::{
    half_turn_median, rotation_runs, TargetContext, PLANNED_ROTATION_MIN_DEG,
};
use super::{ImageMetrics, ImageQualityResult, IssueCategory, PointingQuality};
use psf_stacking::hosted::wrap_half_turn;

impl SequenceAnalyzer {
    /// Convert per-frame pixel solutions into absolute pointing quality plus
    /// robust sequence-relative jump/drift evidence.
    pub(super) fn analyze_pointing(
        &self,
        images: &[ImageMetrics],
        context: &TargetContext,
    ) -> Vec<Option<PointingQuality>> {
        let solved_candidates: Vec<usize> = images
            .iter()
            .enumerate()
            .filter_map(|(idx, image)| {
                image
                    .astrometry
                    .as_ref()
                    .filter(|a| a.pixel_solved)
                    .map(|_| idx)
            })
            .collect();
        let has_expected_target = !solved_candidates.is_empty()
            && solved_candidates.iter().all(|&idx| {
                images[idx]
                    .astrometry
                    .as_ref()
                    .is_some_and(|a| a.separation_arcsec.is_some())
            });
        let tangent_origin = solved_candidates.iter().find_map(|&idx| {
            let a = images[idx].astrometry.as_ref()?;
            Some((a.solved_center_ra_deg?, a.solved_center_dec_deg?))
        });
        let solved_points: Vec<(usize, f64, f64)> = solved_candidates
            .iter()
            .filter_map(|&idx| {
                let a = images[idx].astrometry.as_ref()?;
                let (east, north) = if has_expected_target {
                    (a.east_offset_arcsec?, a.north_offset_arcsec?)
                } else {
                    tangent_plane_offset_arcsec(
                        tangent_origin?,
                        (a.solved_center_ra_deg?, a.solved_center_dec_deg?),
                    )?
                };
                Some((idx, east, north))
            })
            .collect();
        let solved_indices = solved_points
            .iter()
            .map(|(idx, _, _)| *idx)
            .collect::<Vec<_>>();

        let mut quality: Vec<Option<PointingQuality>> = images
            .iter()
            .map(|image| {
                let a = image.astrometry.as_ref()?;
                let fraction = has_expected_target
                    .then_some(a.separation_arcsec)
                    .flatten()
                    .zip(a.field_short_axis_arcsec)
                    .filter(|(_, field)| *field > 0.0)
                    .map(|(separation, field)| separation / field);
                // Absolute off-target flags are assigned below once the
                // segment's own cluster is known: a consistently displaced
                // segment is deliberate framing, not a pointing failure.
                // Target Scheduler and PSF Guard's import both store 0 for a
                // target whose rotation was never planned, so 0 is "no plan".
                let planned_rotation = a.planned_rotation_deg.filter(|planned| *planned != 0.0);
                let mut flags = Vec::new();
                if a.pixel_solved && a.target_in_frame == Some(false) {
                    flags.push(IssueCategory::OffTarget);
                }
                if a.solve_failed && a.image_quality_evidence {
                    flags.push(IssueCategory::PlateSolveFailed);
                }
                Some(PointingQuality {
                    pixel_solved: a.pixel_solved,
                    solve_failed: a.solve_failed,
                    image_quality_evidence: a.image_quality_evidence,
                    expected_target: has_expected_target && a.pixel_solved,
                    flags,
                    east_offset_arcsec: has_expected_target
                        .then_some(a.east_offset_arcsec)
                        .flatten(),
                    north_offset_arcsec: has_expected_target
                        .then_some(a.north_offset_arcsec)
                        .flatten(),
                    separation_arcsec: has_expected_target.then_some(a.separation_arcsec).flatten(),
                    field_fraction_offset: fraction,
                    reference_offset_arcsec: None,
                    reference_field_fraction: None,
                    drift_rate_arcsec_per_hour: None,
                    field_rotation_deg: a.field_rotation_deg,
                    field_mirrored: a.field_mirrored,
                    rotation_skew_deg: None,
                    rotator_skew_deg: None,
                    planned_rotation_deg: planned_rotation,
                    planned_rotation_offset_deg: a.field_rotation_deg.zip(planned_rotation).map(
                        |(solved, planned)| {
                            // A mirrored field turns the other way for the
                            // same position angle.
                            let solved = if a.field_mirrored == Some(true) {
                                -solved
                            } else {
                                solved
                            };
                            wrap_half_turn(solved - planned)
                        },
                    ),
                    rotation_off_plan: false,
                    matched_stars: a.matched_stars,
                    rms_arcsec: a.rms_arcsec,
                    error: a.error.clone(),
                })
            })
            .collect();

        for &(idx, east, north) in &solved_points {
            if let Some(pointing) = quality[idx].as_mut() {
                pointing.east_offset_arcsec = Some(east);
                pointing.north_offset_arcsec = Some(north);
                pointing.separation_arcsec = Some(east.hypot(north));
            }
        }

        if solved_indices.len() < 3 {
            // Too few solves to know the segment's own cluster. A target fully
            // outside the footprint is still unambiguous; a large in-frame
            // offset could be deliberate framing, so warn instead of flagging.
            if has_expected_target {
                for &idx in &solved_indices {
                    let target_outside = images[idx]
                        .astrometry
                        .as_ref()
                        .and_then(|a| a.target_in_frame)
                        == Some(false);
                    if let Some(pointing) = quality[idx].as_mut() {
                        let far = pointing
                            .field_fraction_offset
                            .is_some_and(|fraction| fraction >= 0.20);
                        if target_outside {
                            push_issue(&mut pointing.flags, IssueCategory::OffTarget);
                        } else if far {
                            push_issue(&mut pointing.flags, IssueCategory::StableOffset);
                        }
                    }
                }
            }
            return quality;
        }

        let field = median(
            &solved_indices
                .iter()
                .filter_map(|&idx| images[idx].astrometry.as_ref()?.field_short_axis_arcsec)
                .collect::<Vec<_>>(),
        );

        // Discover stable framing clusters before measuring residuals. A
        // single global median turns an intentional mid-session composition
        // change into an outlier cluster and can auto-reject every frame in
        // the second composition. Single-link clustering keeps gradual drift
        // connected while separating genuine step changes.
        let cluster_threshold = (0.08 * field).max(30.0);
        let cluster_labels = pointing_cluster_labels(&solved_points, cluster_threshold);
        let cluster_count = cluster_labels
            .iter()
            .copied()
            .max()
            .map_or(0, |label| label + 1);
        let mut cluster_east = vec![Vec::new(); cluster_count];
        let mut cluster_north = vec![Vec::new(); cluster_count];
        for ((_, east, north), &label) in solved_points.iter().zip(&cluster_labels) {
            cluster_east[label].push(*east);
            cluster_north[label].push(*north);
        }
        let cluster_centers = cluster_east
            .iter()
            .zip(&cluster_north)
            .map(|(east, north)| (median(east), median(north)))
            .collect::<Vec<_>>();
        let distances = solved_points
            .iter()
            .zip(&cluster_labels)
            .map(|((_, east, north), &label)| {
                let center = cluster_centers[label];
                (*east - center.0).hypot(*north - center.1)
            })
            .collect::<Vec<_>>();

        // Build contiguous runs of cluster membership. A run that leaves a
        // cluster and returns to that same cluster is a tracking excursion;
        // any other run with at least three solves is enough evidence for a
        // stable deliberate framing segment, including A -> B -> C mosaics.
        let mut runs = Vec::new();
        let mut position_to_run = vec![0usize; cluster_labels.len()];
        let mut start = 0usize;
        while start < cluster_labels.len() {
            let label = cluster_labels[start];
            let mut end = start;
            while end + 1 < cluster_labels.len() && cluster_labels[end + 1] == label {
                end += 1;
            }
            let run_idx = runs.len();
            for entry in &mut position_to_run[start..=end] {
                *entry = run_idx;
            }
            runs.push((start, end, label));
            start = end + 1;
        }
        let mut jump_run = vec![false; runs.len()];
        let mut stable_run = vec![false; runs.len()];
        for (run_idx, &(start, end, label)) in runs.iter().enumerate() {
            let returns_to_same_cluster = start > 0
                && end + 1 < cluster_labels.len()
                && cluster_labels[start - 1] == cluster_labels[end + 1]
                && cluster_labels[start - 1] != label;
            let run_len = end - start + 1;
            jump_run[run_idx] = returns_to_same_cluster && run_len * 2 < solved_points.len();
            stable_run[run_idx] = run_len >= 3 && !returns_to_same_cluster;
        }

        for (position, &idx) in solved_indices.iter().enumerate() {
            let target_outside = images[idx]
                .astrometry
                .as_ref()
                .and_then(|a| a.target_in_frame)
                == Some(false);
            if let Some(pointing) = quality[idx].as_mut() {
                pointing.reference_offset_arcsec = Some(distances[position]);
                if field > 0.0 {
                    pointing.reference_field_fraction = Some(distances[position] / field);
                }
                if has_expected_target {
                    // A target outside the solved footprint is unambiguous.
                    // Otherwise a far but stable framing run is advisory; a
                    // short/unclustered departure remains rejectable.
                    let far = pointing
                        .field_fraction_offset
                        .is_some_and(|fraction| fraction >= 0.20);
                    let run_idx = position_to_run[position];
                    if target_outside || (far && !stable_run[run_idx]) {
                        push_issue(&mut pointing.flags, IssueCategory::OffTarget);
                    } else if far {
                        push_issue(&mut pointing.flags, IssueCategory::StableOffset);
                    }
                }
            }
        }

        for (run_idx, &(start, end, _)) in runs.iter().enumerate() {
            if jump_run[run_idx] {
                for &idx in &solved_indices[start..=end] {
                    if let Some(pointing) = quality[idx].as_mut() {
                        push_issue(&mut pointing.flags, IssueCategory::PointingJump);
                    }
                }
            }
        }

        // Fit drift within each contiguous framing segment. A step between
        // stable compositions must not manufacture a session-wide slope.
        for (run_idx, &(start, end, _)) in runs.iter().enumerate() {
            if jump_run[run_idx] {
                continue;
            }
            let time_values: Vec<(usize, f64, f64, f64)> = solved_points[start..=end]
                .iter()
                .filter_map(|&(idx, east, north)| {
                    let timestamp = images[idx].timestamp? as f64;
                    Some((idx, timestamp, east, north))
                })
                .collect();
            if time_values.len() < 4 {
                continue;
            }
            let origin = time_values[0].1;
            let times_hours = time_values
                .iter()
                .map(|(_, timestamp, _, _)| (timestamp - origin) / 3600.0)
                .collect::<Vec<_>>();
            let east_values = time_values
                .iter()
                .map(|(_, _, east, _)| *east)
                .collect::<Vec<_>>();
            let north_values = time_values
                .iter()
                .map(|(_, _, _, north)| *north)
                .collect::<Vec<_>>();
            let east_slope = theil_sen_slope(&times_hours, &east_values);
            let north_slope = theil_sen_slope(&times_hours, &north_values);
            let drift_rate = east_slope.hypot(north_slope);
            let duration_hours = times_hours.last().copied().unwrap_or(0.0);
            // Estimate dither/noise after removing the robust trend. Using
            // scatter around the raw median would let a real monotonic drift
            // inflate its own threshold until it became undetectable.
            let east_intercept = median(
                &east_values
                    .iter()
                    .zip(&times_hours)
                    .map(|(value, hours)| value - east_slope * hours)
                    .collect::<Vec<_>>(),
            );
            let north_intercept = median(
                &north_values
                    .iter()
                    .zip(&times_hours)
                    .map(|(value, hours)| value - north_slope * hours)
                    .collect::<Vec<_>>(),
            );
            let trend_residuals = east_values
                .iter()
                .zip(&north_values)
                .zip(&times_hours)
                .map(|((east, north), hours)| {
                    (east - (east_intercept + east_slope * hours))
                        .hypot(north - (north_intercept + north_slope * hours))
                })
                .collect::<Vec<_>>();
            let residual_median = median(&trend_residuals);
            let residual_mad = median(
                &trend_residuals
                    .iter()
                    .map(|residual| (residual - residual_median).abs())
                    .collect::<Vec<_>>(),
            );
            let drift_threshold = (6.0 * residual_mad).max(0.08 * field).max(30.0);
            if drift_rate * duration_hours > drift_threshold {
                let first_east = time_values[0].2;
                let first_north = time_values[0].3;
                for ((idx, _, east, north), &hours) in time_values.iter().zip(&times_hours) {
                    let idx = *idx;
                    if let Some(pointing) = quality[idx].as_mut() {
                        pointing.drift_rate_arcsec_per_hour = Some(drift_rate);
                        let from_start = (*east - first_east).hypot(*north - first_north);
                        if hours > 0.0 && from_start > drift_threshold {
                            push_issue(&mut pointing.flags, IssueCategory::PointingDrift);
                        }
                    }
                }
            }
        }

        // Field rotation is judged inside each framing segment. Consecutive
        // frames whose rotation agrees within the tolerance form a rotation
        // run; a run of three or more is a framing the rotator held, as a
        // pointing cluster of three is deliberate framing, so a re-rotation
        // mid-session is not a fault. A shorter run is skew: the frame sits
        // away from the framing on either side of it. A half turn is the
        // same framing, so a meridian flip is never skew.
        let tolerance = self.config.rotation_skew_tolerance_deg;
        for &(start, end, _) in &runs {
            let rotations: Vec<(usize, f64)> = solved_indices[start..=end]
                .iter()
                .filter_map(|&idx| {
                    Some((idx, images[idx].astrometry.as_ref()?.field_rotation_deg?))
                })
                .collect();
            if rotations.len() < 3 {
                continue;
            }
            let rotation_runs = rotation_runs(
                &rotations
                    .iter()
                    .map(|(_, rotation)| *rotation)
                    .collect::<Vec<_>>(),
                tolerance,
            );
            // A run that leaves the held angle and comes back to it is an
            // excursion, not framing, however long it lasted short of half
            // the segment: the same rule pointing applies to a jump.
            let returning = |run_index: usize| -> bool {
                let (first, last, _) = rotation_runs[run_index];
                run_index > 0
                    && run_index + 1 < rotation_runs.len()
                    && wrap_half_turn(
                        rotation_runs[run_index - 1].2 - rotation_runs[run_index + 1].2,
                    )
                    .abs()
                        <= tolerance
                    && (last - first + 1) * 2 < rotations.len()
            };
            let held: Vec<(usize, usize, f64)> = rotation_runs
                .iter()
                .enumerate()
                .filter(|(run_index, (first, last, _))| {
                    last - first + 1 >= 3 && !returning(*run_index)
                })
                .map(|(_, run)| *run)
                .collect();
            for (run_index, &(first, last, center)) in rotation_runs.iter().enumerate() {
                let stable = last - first + 1 >= 3 && !returning(run_index);
                // A short run is measured against the nearest held framing;
                // with none held, against the segment as a whole.
                let reference = if stable {
                    center
                } else {
                    held.iter()
                        .min_by_key(|(held_first, held_last, _)| {
                            if *held_last < first {
                                first - held_last
                            } else {
                                held_first - last
                            }
                        })
                        .map(|(_, _, held_center)| *held_center)
                        .unwrap_or_else(|| {
                            half_turn_median(
                                &rotations
                                    .iter()
                                    .map(|(_, rotation)| *rotation)
                                    .collect::<Vec<_>>(),
                            )
                        })
                };
                for &(idx, rotation) in &rotations[first..=last] {
                    if let Some(pointing) = quality[idx].as_mut() {
                        let residual = wrap_half_turn(rotation - reference);
                        pointing.rotation_skew_deg = Some(residual);
                        if !stable && residual.abs() > tolerance {
                            push_issue(&mut pointing.flags, IssueCategory::RotationSkew);
                        }
                    }
                }
            }
        }

        // A frame whose field turned away from the target's framing while
        // its rotator reported no such turn is skew however long the run
        // lasted: the rotator slipped or lost its sync, or the camera was
        // turned by hand, and none of that is framing anyone chose.
        for (idx, image) in images.iter().enumerate() {
            let Some(skew) = image
                .astrometry
                .as_ref()
                .and_then(|astrometry| context.rotator_slip(astrometry))
            else {
                continue;
            };
            if let Some(pointing) = quality[idx].as_mut() {
                pointing.rotator_skew_deg = Some(skew);
                push_issue(&mut pointing.flags, IssueCategory::RotationSkew);
            }
        }

        // A frame shot at another angle than the target's planned rotation
        // is skew however many frames share that angle: a whole night or a
        // whole target can be off plan. The offset is taken modulo a half
        // turn, so a meridian flip matches the plan.
        for pointing in quality.iter_mut().flatten() {
            if pointing
                .planned_rotation_offset_deg
                .is_some_and(|offset| offset.abs() > PLANNED_ROTATION_MIN_DEG)
            {
                pointing.rotation_off_plan = true;
                push_issue(&mut pointing.flags, IssueCategory::RotationSkew);
            }
        }

        quality
    }

    pub(super) fn merge_pointing_issues(&self, results: &mut [ImageQualityResult]) {
        for result in results {
            if let Some(category) = result.category.clone() {
                push_issue(&mut result.flags, category);
            }
            let Some(pointing) = result.pointing.as_ref() else {
                continue;
            };
            for flag in &pointing.flags {
                push_issue(&mut result.flags, flag.clone());
            }

            let original_category = result.category.clone();
            let (category, astrometry_detail, reason) = if pointing
                .flags
                .contains(&IssueCategory::OffTarget)
            {
                let fraction = pointing.field_fraction_offset.unwrap_or(0.0) * 100.0;
                (
                    Some(IssueCategory::OffTarget),
                    Some(format!(
                        "Plate solution places the intended target {:.0}% of the short field dimension from center{}.",
                        fraction,
                        if fraction >= 100.0 { " (outside the frame)" } else { "" }
                    )),
                    Some(format!(
                        "[Auto] Astrometry: Off target - score {:.2}; offset {:.0}% of field",
                        result.quality_score, fraction
                    )),
                )
            } else if pointing.flags.contains(&IssueCategory::PointingJump) {
                (
                    Some(IssueCategory::PointingJump),
                    Some(format!(
                        "Solved center jumped {:.0} arcsec outside the sequence dither envelope.",
                        pointing.reference_offset_arcsec.unwrap_or(0.0)
                    )),
                    Some(format!(
                        "[Auto] Astrometry: Tracking lost - score {:.2}; pointing jump {:.0} arcsec",
                        result.quality_score,
                        pointing.reference_offset_arcsec.unwrap_or(0.0)
                    )),
                )
            } else if pointing.flags.contains(&IssueCategory::PointingDrift) {
                (
                    Some(IssueCategory::PointingDrift),
                    Some(format!(
                        "Solved center drifted at {:.0} arcsec/hour beyond the sequence dither envelope.",
                        pointing.drift_rate_arcsec_per_hour.unwrap_or(0.0)
                    )),
                    Some(format!(
                        "[Auto] Astrometry: Tracking drift - score {:.2}; {:.0} arcsec/hour",
                        result.quality_score,
                        pointing.drift_rate_arcsec_per_hour.unwrap_or(0.0)
                    )),
                )
            } else if let Some(skew) = pointing
                .rotator_skew_deg
                .filter(|_| pointing.flags.contains(&IssueCategory::RotationSkew))
            {
                (
                    Some(IssueCategory::RotationSkew),
                    Some(format!(
                        "Solved field rotation sits {skew:+.1}° from the angle the rotator \
                         reported, beyond this rig's usual offset, and away from the framing \
                         the rest of the target shares: the field turned while the rotator \
                         claimed to hold still, so it slipped, lost its sync, or the camera \
                         was turned by hand. This frame overlaps the others less and crops \
                         the stack."
                    )),
                    Some(format!(
                        "[Auto] Astrometry: Rotator slip - score {:.2}; field {skew:+.1}° from the rotator's angle",
                        result.quality_score
                    )),
                )
            } else if let Some((offset, planned)) = pointing
                .planned_rotation_offset_deg
                .zip(pointing.planned_rotation_deg)
                .filter(|_| pointing.rotation_off_plan)
            {
                (
                    Some(IssueCategory::RotationSkew),
                    Some(format!(
                        "Solved field rotation sits {offset:+.1}° from the {planned:.1}° rotation \
                         planned for the target, so this frame does not match the planned \
                         framing. A meridian flip turns the field by a half turn and still \
                         matches the plan."
                    )),
                    Some(format!(
                        "[Auto] Astrometry: Rotation off plan - score {:.2}; {offset:+.1}° from the planned {planned:.1}°",
                        result.quality_score
                    )),
                )
            } else if pointing.flags.contains(&IssueCategory::RotationSkew) {
                let skew = pointing.rotation_skew_deg.unwrap_or(0.0);
                (
                    Some(IssueCategory::RotationSkew),
                    Some(format!(
                        "Solved field rotation sits {skew:+.1}° from the rest of its framing segment, \
                         so this frame overlaps the others less and crops the stack."
                    )),
                    Some(format!(
                        "[Auto] Astrometry: Rotation skew - score {:.2}; {skew:+.1}° from the sequence",
                        result.quality_score
                    )),
                )
            } else if pointing.flags.contains(&IssueCategory::PlateSolveFailed) {
                let corroborated = matches!(
                    original_category,
                    Some(
                        IssueCategory::LikelyClouds
                            | IssueCategory::PossibleObstruction
                            | IssueCategory::TrackingError
                            | IssueCategory::WindShake
                    )
                );
                if corroborated {
                    // Same pointing scale as the other pointing caps: this
                    // is pointing evidence too, and 0% must stop it biting.
                    result.quality_score = PenaltyScales::scale_cap(
                        self.config.penalty_scales.pointing,
                        result.quality_score,
                        0.30,
                    );
                }
                (
                    original_category.or(Some(IssueCategory::PlateSolveFailed)),
                    Some(format!(
                        "Pixel plate solve failed{}{}.",
                        if corroborated {
                            " and the frame has independent quality degradation"
                        } else {
                            ""
                        },
                        pointing
                            .error
                            .as_deref()
                            .map(|error| format!(": {error}"))
                            .unwrap_or_default()
                    )),
                    corroborated.then(|| {
                        format!(
                            "[Auto] Quality: Plate solve failed + image degradation - score {:.2}",
                            result.quality_score
                        )
                    }),
                )
            } else if pointing.flags.contains(&IssueCategory::StableOffset) {
                (
                    original_category.or(Some(IssueCategory::StableOffset)),
                    Some(format!(
                        "Sequence is consistently offset {:.0}% of the short field dimension from the intended target; likely deliberate framing, not auto-rejected.",
                        pointing.field_fraction_offset.unwrap_or(0.0) * 100.0
                    )),
                    None,
                )
            } else {
                (original_category, None, None)
            };
            result.category = category;
            // A pointing scale of zero means "ignore this evidence": the
            // caps above already leave the score alone, and the rejection
            // recommendation must not survive either — the recommended
            // preset, stack exclusion, and CLI regrade key off
            // regrade_reason. Categories, flags, and details stay visible.
            result.regrade_reason = if self.config.penalty_scales.pointing == 0.0 {
                None
            } else {
                reason
            };
            if let Some(astrometry_detail) = astrometry_detail {
                prepend_detail(&mut result.details, &astrometry_detail);
            }
        }
    }
}

pub(super) fn pointing_normalized(pointing: &PointingQuality) -> Option<f64> {
    if pointing.pixel_solved {
        // A stable-offset segment is deliberately framed: score its frames on
        // the residual from the segment's own center, not the target offset,
        // so consistent framing does not depress the whole sequence.
        let fraction = if pointing.flags.contains(&IssueCategory::StableOffset) {
            pointing
                .reference_field_fraction
                .or(pointing.field_fraction_offset)?
        } else {
            pointing.field_fraction_offset?
        };
        let base = (1.0 - ((fraction - 0.02) / 0.18)).clamp(0.0, 1.0);
        if pointing.flags.iter().any(|flag| {
            matches!(
                flag,
                IssueCategory::OffTarget
                    | IssueCategory::PointingJump
                    | IssueCategory::PointingDrift
                    | IssueCategory::RotationSkew
            )
        }) {
            Some(base.min(0.10))
        } else {
            Some(base)
        }
    } else if pointing.solve_failed && pointing.image_quality_evidence {
        // Failure is weak evidence by itself. It lowers the score modestly
        // when comparable frames solve, while regrading still requires an
        // independent quality signal.
        Some(0.50)
    } else {
        None
    }
}

pub(super) fn apply_pointing_score(
    score: f64,
    pointing: Option<&PointingQuality>,
    scale: f64,
) -> f64 {
    let Some(pointing) = pointing else {
        return score;
    };
    let cap = if pointing.flags.contains(&IssueCategory::OffTarget) {
        0.20
    } else if pointing.flags.iter().any(|flag| {
        matches!(
            flag,
            IssueCategory::PointingJump
                | IssueCategory::PointingDrift
                | IssueCategory::RotationSkew
        )
    }) {
        0.30
    } else {
        return score;
    };
    PenaltyScales::scale_cap(scale, score, cap)
}

/// Group solved centers by spatial connectivity. Single-link clustering is
/// intentional: a gradual tracking drift remains one cluster through its
/// short consecutive steps, while a discrete framing change forms another.
fn pointing_cluster_labels(points: &[(usize, f64, f64)], threshold_arcsec: f64) -> Vec<usize> {
    fn find(parent: &mut [usize], value: usize) -> usize {
        if parent[value] != value {
            parent[value] = find(parent, parent[value]);
        }
        parent[value]
    }

    let mut parent = (0..points.len()).collect::<Vec<_>>();
    for left in 0..points.len() {
        for right in (left + 1)..points.len() {
            let distance =
                (points[left].1 - points[right].1).hypot(points[left].2 - points[right].2);
            if distance <= threshold_arcsec {
                let left_root = find(&mut parent, left);
                let right_root = find(&mut parent, right);
                if left_root != right_root {
                    parent[right_root] = left_root;
                }
            }
        }
    }

    let mut labels = std::collections::HashMap::new();
    (0..points.len())
        .map(|position| {
            let root = find(&mut parent, position);
            let next = labels.len();
            *labels.entry(root).or_insert(next)
        })
        .collect()
}

/// Project a solved sky position into a gnomonic plane centered on `origin`.
/// This supports relative tracking analysis when no authoritative target
/// coordinate is available and remains correct across RA=0 and near poles.
fn tangent_plane_offset_arcsec(origin: (f64, f64), position: (f64, f64)) -> Option<(f64, f64)> {
    let delta_ra = (position.0 - origin.0).to_radians();
    let dec = position.1.to_radians();
    let origin_dec = origin.1.to_radians();
    let denominator = origin_dec.sin() * dec.sin() + origin_dec.cos() * dec.cos() * delta_ra.cos();
    if denominator <= 1e-12 {
        return None;
    }
    let radians_to_arcsec = 180.0 / std::f64::consts::PI * 3600.0;
    let east = dec.cos() * delta_ra.sin() / denominator * radians_to_arcsec;
    let north = (origin_dec.cos() * dec.sin() - origin_dec.sin() * dec.cos() * delta_ra.cos())
        / denominator
        * radians_to_arcsec;
    (east.is_finite() && north.is_finite()).then_some((east, north))
}

#[cfg(test)]
mod tests;
