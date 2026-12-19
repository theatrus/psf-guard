//! Merging a frame's stored quality results into its metrics: the
//! detector and spatial results, the photometric signals and the plate
//! solve, each only when it was measured from the current source.

use crate::nina_metadata::{
    filename_from_metadata, filename_from_value, rotator_position_from_metadata,
};

/// The FITS basename and what the row's FWHM says, from one parse of an
/// acquiredimage metadata JSON blob.
pub fn row_facts(metadata_json: &str) -> Option<(String, crate::star_detection::FwhmEvidence)> {
    let metadata: serde_json::Value = serde_json::from_str(metadata_json).ok()?;
    Some((
        filename_from_value(&metadata)?,
        crate::star_detection::FwhmEvidence::of_value(&metadata),
    ))
}

/// Fetch the filename-validated stored scan entry for an image, if any.
pub fn stored_entry_for(
    store: &crate::spatial_scan::SharedSpatialStore,
    image_id: psf_stacking::ids::ImageId,
    metadata_json: &str,
    mapped_source_revision: Option<&str>,
) -> Option<crate::spatial_scan::StoredSpatialMetrics> {
    let (file_only, fwhm) = row_facts(metadata_json)?;
    crate::spatial_scan::valid_quality_entry_for_source(
        store,
        image_id,
        &file_only,
        mapped_source_revision,
        fwhm,
    )
}

/// Run the cross-frame photometric pass (transparency, localized extinction,
/// per-cell temporal baselines) over one filter group and merge the signals
/// into its `ImageMetrics`. `entries` parallels `metrics` index-for-index;
/// frames without a stored scan entry contribute empty inputs and receive no
/// signals. Frames are bucketed by exposure, and by instrument where the
/// group holds several (flux ratios are only meaningful within one rig and
/// one exposure length), and split into sessions before the pass.
pub fn merge_photometric_signals(
    metrics: &mut [crate::sequence_analysis::ImageMetrics],
    entries: &[Option<crate::spatial_scan::StoredSpatialMetrics>],
    session_gap_minutes: u64,
) {
    use crate::photometry::{
        sequence_screening_signals, split_sessions, FrameInputs, PhotometryConfig,
    };

    if metrics.len() != entries.len() {
        return;
    }

    // Time order (the analyzer applies the same stable sort later).
    let mut order: Vec<usize> = (0..metrics.len()).collect();
    order.sort_by_key(|&i| (metrics[i].timestamp.unwrap_or(0), metrics[i].image_id));

    // Bucket by exposure seconds, and by instrument where the group holds
    // two or more (see sequence_analysis::instruments_differ).
    let instruments_differ = crate::sequence_analysis::instruments_differ(
        metrics.iter().map(|metric| metric.instrument.as_deref()),
    );
    let mut buckets: std::collections::BTreeMap<(Option<String>, i64), Vec<usize>> =
        std::collections::BTreeMap::new();
    for &i in &order {
        let exposure = entries[i]
            .as_ref()
            .and_then(|e| e.exposure_s)
            .map(|e| e.round() as i64)
            .unwrap_or(-1);
        buckets
            .entry((
                instruments_differ
                    .then(|| metrics[i].instrument.clone())
                    .flatten(),
                exposure,
            ))
            .or_default()
            .push(i);
    }

    let phot_config = PhotometryConfig::default();
    let gap_seconds = (session_gap_minutes * 60) as i64;
    for indices in buckets.values() {
        let timestamps: Vec<Option<i64>> = indices.iter().map(|&i| metrics[i].timestamp).collect();
        for session in split_sessions(&timestamps, gap_seconds) {
            let session_idx: Vec<usize> = session.iter().map(|&s| indices[s]).collect();
            let inputs: Vec<FrameInputs> = session_idx
                .iter()
                .map(|&i| match &entries[i] {
                    Some(e) => FrameInputs {
                        catalog: e.catalog.clone(),
                        star_cell_counts: e.star_cell_counts.clone(),
                        bg_cell_medians: e.bg_cell_medians.clone(),
                    },
                    None => FrameInputs::default(),
                })
                .collect();
            let dims = session_idx.iter().find_map(|&i| {
                entries[i].as_ref().and_then(|e| {
                    (e.width > 0 && e.grid_cols > 0).then_some((
                        e.width,
                        e.height,
                        e.grid_cols,
                        e.grid_rows,
                    ))
                })
            });
            let Some((width, height, grid_cols, grid_rows)) = dims else {
                continue;
            };
            let signals = sequence_screening_signals(
                &inputs,
                width,
                height,
                (grid_cols, grid_rows),
                &phot_config,
            );
            for (&i, sig) in session_idx.iter().zip(signals) {
                let m = &mut metrics[i];
                m.transparency = sig.transparency;
                m.extinction_cell_fraction = sig.extinction_cell_fraction;
                m.star_cell_drop_fraction = sig.star_cell_drop_fraction;
                m.bg_cell_rise_fraction = sig.bg_cell_rise_fraction;
                m.bg_cell_fall_fraction = sig.bg_cell_fall_fraction;
                if let Some(entry) = entries[i].as_ref() {
                    let cells = entry.grid_cols.saturating_mul(entry.grid_rows);
                    if cells > 0 && entry.width > 0 && entry.height > 0 {
                        let low_star_cells = if entry.star_dead_cells.len() == cells {
                            entry.star_dead_cells.clone()
                        } else if entry.star_cell_counts.len() == cells {
                            crate::spatial_analysis::star_dead_cell_flags(
                                &entry.star_cell_counts,
                                crate::spatial_analysis::SpatialAnalysisConfig::default()
                                    .dead_cell_ratio,
                            )
                        } else {
                            vec![false; cells]
                        };
                        m.spatial_evidence =
                            Some(crate::sequence_analysis::QualityRegionEvidence::from_scan(
                                (entry.grid_cols, entry.grid_rows),
                                (entry.width, entry.height),
                                &low_star_cells,
                                &entry.bg_glow_cells,
                                &sig,
                                phot_config.local_extinction_ratio,
                            ));
                    }
                }
            }
        }
    }
}

/// Merge fresh detector and spatial results from the per-DB quality cache.
/// The scan's star count and HFR go in `scan_stars`, beside the capture
/// software's, for `choose_star_source` to pick between per set; the spatial
/// fields fill values that N.I.N.A. does not store.
pub fn merge_spatial_metrics(
    metrics: &mut crate::sequence_analysis::ImageMetrics,
    store: &crate::spatial_scan::SharedSpatialStore,
    metadata_json: &str,
    mapped_source_revision: Option<&str>,
) {
    let Some((file_only, fwhm)) = row_facts(metadata_json) else {
        return;
    };
    if let Some(entry) = crate::spatial_scan::valid_entry_for_source(
        store,
        metrics.image_id,
        &file_only,
        mapped_source_revision,
    ) {
        // Stars measured some other way than the rig's settings give now
        // are not compared with the rest; the next scan measures them again.
        let current_detector = crate::spatial_scan::detection_is_current(&entry, fwhm);
        // Only the stand-in where N.I.N.A.'s detector found nothing; Hocus
        // Focus as the rig's own detector scores in full.
        let fallback = entry.detector == crate::frame_stars::FALLBACK_DETECTOR;
        // Measured on calibrated pixels: bias and dark removed, flat
        // divided. Such a frame is scored only against others like it.
        if entry.source_revision.as_deref().is_some_and(|revision| {
            revision.starts_with(crate::spatial_scan::CALIBRATED_SOURCE_PREFIX)
        }) {
            metrics.pixel_domain = crate::sequence_analysis::PixelDomain::Calibrated;
        }
        let measured = entry.star_count as f64;
        let recorded = metrics.star_count;
        // One measurement that finds no stars where the other finds plenty
        // is a failed measurement, not a ruined frame: drop it, and what the
        // same pass derived from it, so the score renormalizes instead.
        let scan_failed = current_detector
            && measured == 0.0
            && recorded.is_some_and(|stars| stars >= crate::sequence_analysis::CORROBORATING_STARS);
        if scan_failed {
            tracing::debug!(
                "image {}: quality scan found no stars where the capture software found {:?}; \
                 ignoring the scan's star measurements",
                metrics.image_id,
                recorded
            );
            // Still a scan: the set's source must not flip because of it.
            metrics.scan_stars = Some(crate::sequence_analysis::StarMeasure::default());
        } else if current_detector {
            let corroborates_zero =
                recorded == Some(0.0) && measured < crate::sequence_analysis::CORROBORATING_STARS;
            if recorded == Some(0.0) && !corroborates_zero {
                metrics.star_count = None;
                metrics.hfr = None;
            }
            // A handful of stars beside a recorded zero agrees with it: the
            // frame is as good as starless.
            metrics.scan_stars = Some(if corroborates_zero {
                crate::sequence_analysis::StarMeasure {
                    star_count: Some(0.0),
                    hfr: None,
                }
            } else if fallback {
                // HocusFocus's HFR is on another scale from Fast's; scored
                // beside the set's it could become the reference for all.
                metrics.fallback_stars = Some(crate::sequence_analysis::StarMeasure {
                    star_count: Some(measured),
                    hfr: (entry.avg_hfr > 0.0).then_some(entry.avg_hfr),
                });
                crate::sequence_analysis::StarMeasure {
                    star_count: Some(measured),
                    hfr: None,
                }
            } else {
                crate::sequence_analysis::StarMeasure {
                    star_count: Some(measured),
                    hfr: (entry.avg_hfr > 0.0).then_some(entry.avg_hfr),
                }
            });
        }
        if metrics.dead_cell_fraction.is_none() && !scan_failed {
            metrics.dead_cell_fraction = entry.dead_cell_fraction;
        }
        if metrics.bg_cell_spread.is_none() {
            metrics.bg_cell_spread = Some(entry.bg_cell_spread);
        }
        if metrics.bg_glow_max.is_none() && entry.bg_glow_max > 0.0 {
            metrics.bg_glow_max = Some(entry.bg_glow_max);
        }
        // Capture software rarely records an SNR; the scan's zero point and
        // sky noise fill the scoring dimension that would otherwise drop out.
        if metrics.snr.is_none() {
            metrics.snr = entry.signal_to_noise();
        }
    }
}

/// A light whose saved pixel solve is read: its metadata, where its target
/// and planned rotation are, and the uploaded file mapped to it, if any.
#[derive(Clone, Copy)]
pub struct SolvedLight<'a> {
    pub metadata_json: &'a str,
    pub expected_target: Option<(f64, f64)>,
    pub planned_rotation_deg: Option<f64>,
    pub mapped_source_path: Option<&'a std::path::Path>,
    pub mapped_source_invalid: bool,
}

pub fn merge_astrometry_metrics(
    metrics: &mut crate::sequence_analysis::ImageMetrics,
    cache_dir: &std::path::Path,
    evidence: &crate::astrometry::AstrometryEvidenceCache,
    light: SolvedLight<'_>,
) {
    let SolvedLight {
        metadata_json,
        expected_target,
        planned_rotation_deg,
        mapped_source_path,
        mapped_source_invalid,
    } = light;
    let Some(analysis) = matching_pixel_analysis(
        cache_dir,
        metrics.image_id,
        metadata_json,
        evidence,
        expected_target,
        mapped_source_path,
        mapped_source_invalid,
    ) else {
        return;
    };
    metrics.astrometry = crate::sequence_analysis::astrometry_metrics_from_analysis(&analysis);
    if let Some(astrometry) = metrics.astrometry.as_mut() {
        astrometry.planned_rotation_deg = planned_rotation_deg;
        astrometry.rotator_position_deg = rotator_position_from_metadata(metadata_json);
    }
    metrics.satellite =
        crate::satellites::persisted_analysis(cache_dir, metrics.image_id, &analysis)
            .as_ref()
            .map(crate::sequence_analysis::SatelliteFrameMetrics::from);
}

/// A light's persisted pixel solve attempt, only when it was made from the
/// file the light's row points at now: the file named in its metadata, or
/// the uploaded file mapped to it.
pub fn matching_pixel_analysis(
    cache_dir: &std::path::Path,
    image_id: psf_stacking::ids::ImageId,
    metadata_json: &str,
    evidence: &crate::astrometry::AstrometryEvidenceCache,
    expected_target: Option<(f64, f64)>,
    mapped_source_path: Option<&std::path::Path>,
    mapped_source_invalid: bool,
) -> Option<crate::astrometry::AstrometryAnalysis> {
    if mapped_source_invalid {
        return None;
    }
    let file_only = filename_from_metadata(metadata_json)?;
    let analysis = evidence.evidence_for_source(cache_dir, image_id, expected_target)?;
    cached_pixel_source_matches(
        &analysis.source_fingerprint.canonical_path,
        &file_only,
        mapped_source_path,
    )
    .then_some(analysis)
}

pub fn cached_pixel_source_matches(
    cached_path: &str,
    filename: &str,
    mapped_source_path: Option<&std::path::Path>,
) -> bool {
    let cached_path = std::path::Path::new(cached_path);
    if let Some(mapped_source_path) = mapped_source_path {
        #[cfg(windows)]
        {
            return dunce::simplified(cached_path)
                .to_string_lossy()
                .eq_ignore_ascii_case(&dunce::simplified(mapped_source_path).to_string_lossy());
        }
        #[cfg(not(windows))]
        {
            return cached_path == mapped_source_path;
        }
    }
    cached_path.file_name().and_then(|name| name.to_str()) == Some(filename)
}

#[cfg(test)]
mod cached_pixel_source_tests;
