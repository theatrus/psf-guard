//! How a frame compares with the frames around it in time: drops and rises
//! against a local baseline.

use super::analyzer::SequenceAnalyzer;
use super::ImageMetrics;

impl SequenceAnalyzer {
    /// Compute EWMA-based temporal deviation scores for the sequence.
    pub(super) fn compute_temporal_scores(&self, images: &[ImageMetrics]) -> Vec<f64> {
        let alpha = self.config.ewma_alpha;
        let tw = &self.config.temporal_weights;
        let n = images.len();
        let mut scores = vec![0.0f64; n];

        // EWMA baselines for each metric
        let mut bl_stars: Option<f64> = None;
        let mut bl_bg: Option<f64> = None;
        let mut bl_hfr: Option<f64> = None;
        let mut bl_snr: Option<f64> = None;
        let mut bl_dead: Option<f64> = None;
        // Consecutive frames excluded from the baseline update; bounds the
        // freeze so a permanent condition change becomes the new baseline.
        let mut frozen_streak: usize = 0;

        for i in 0..n {
            let img = &images[i];

            const EPSILON: f64 = 1e-10;

            // Star count deviation (drop is bad)
            let star_dev = if let (Some(val), Some(bl)) = (img.star_count, bl_stars) {
                if bl.abs() > EPSILON {
                    ((bl - val) / bl).max(0.0)
                } else {
                    0.0
                }
            } else {
                0.0
            };

            // Background deviation (rise is bad)
            let bg_dev = if let (Some(val), Some(bl)) = (img.background, bl_bg) {
                if bl.abs() > EPSILON {
                    ((val - bl) / bl).max(0.0)
                } else {
                    0.0
                }
            } else {
                0.0
            };

            // HFR deviation (rise is bad)
            let hfr_dev = if let (Some(val), Some(bl)) = (img.hfr, bl_hfr) {
                if bl.abs() > EPSILON {
                    ((val - bl) / bl).max(0.0)
                } else {
                    0.0
                }
            } else {
                0.0
            };

            // SNR deviation (drop is bad, so negate)
            let snr_dev = if let (Some(val), Some(bl)) = (img.snr, bl_snr) {
                if bl.abs() > EPSILON {
                    ((bl - val) / bl).max(0.0)
                } else {
                    0.0
                }
            } else {
                0.0
            };

            // Dead-cell fraction deviation (absolute rise; the baseline is
            // typically ~0 on clean frames, so a relative change is
            // meaningless).
            let dead_dev = if let (Some(val), Some(bl)) = (img.dead_cell_fraction, bl_dead) {
                (val - bl).max(0.0)
            } else {
                0.0
            };

            scores[i] = tw.star_count * star_dev
                + tw.background * bg_dev
                + tw.hfr * hfr_dev
                + tw.snr * snr_dev
                + tw.spatial * dead_dev;

            // Exclude anomalous frames from the baseline so a slow-growing
            // problem (tree drifting through the field over many frames)
            // cannot normalize itself into the baseline — but only for a
            // bounded number of frames. A longer run is a new steady state
            // (moonrise, light dome): re-seed the baselines from the current
            // frame so the rest of the session is not scored anomalous.
            if scores[i] > self.config.baseline_freeze_threshold {
                frozen_streak += 1;
                if frozen_streak < self.config.baseline_freeze_max_frames.max(1) {
                    continue;
                }
                // Regime change accepted: hard re-seed instead of EWMA blend.
                bl_stars = img.star_count.or(bl_stars);
                bl_bg = img.background.or(bl_bg);
                bl_hfr = img.hfr.or(bl_hfr);
                bl_snr = img.snr.or(bl_snr);
                bl_dead = img.dead_cell_fraction.or(bl_dead);
                frozen_streak = 0;
                continue;
            }
            frozen_streak = 0;

            // Update EWMA baselines
            if let Some(val) = img.star_count {
                bl_stars = Some(match bl_stars {
                    Some(bl) => alpha * val + (1.0 - alpha) * bl,
                    None => val,
                });
            }
            if let Some(val) = img.background {
                bl_bg = Some(match bl_bg {
                    Some(bl) => alpha * val + (1.0 - alpha) * bl,
                    None => val,
                });
            }
            if let Some(val) = img.hfr {
                bl_hfr = Some(match bl_hfr {
                    Some(bl) => alpha * val + (1.0 - alpha) * bl,
                    None => val,
                });
            }
            if let Some(val) = img.snr {
                bl_snr = Some(match bl_snr {
                    Some(bl) => alpha * val + (1.0 - alpha) * bl,
                    None => val,
                });
            }
            if let Some(val) = img.dead_cell_fraction {
                bl_dead = Some(match bl_dead {
                    Some(bl) => alpha * val + (1.0 - alpha) * bl,
                    None => val,
                });
            }
        }

        scores
    }
}

impl SequenceAnalyzer {
    /// Compute fractional drop relative to a local baseline (preceding frames).
    pub(super) fn compute_fractional_drop(
        &self,
        images: &[ImageMetrics],
        anomalous: &[bool],
        idx: usize,
        f: impl Fn(&ImageMetrics) -> Option<f64>,
    ) -> f64 {
        let current = match f(&images[idx]) {
            Some(v) => v,
            None => return 0.0,
        };

        let baseline = self.local_baseline(images, anomalous, idx, &f);
        if baseline.abs() < 1e-10 {
            return 0.0;
        }
        ((baseline - current) / baseline).max(0.0)
    }

    /// Compute fractional rise relative to a local baseline (preceding frames).
    pub(super) fn compute_fractional_rise(
        &self,
        images: &[ImageMetrics],
        anomalous: &[bool],
        idx: usize,
        f: impl Fn(&ImageMetrics) -> Option<f64>,
    ) -> f64 {
        let current = match f(&images[idx]) {
            Some(v) => v,
            None => return 0.0,
        };

        let baseline = self.local_baseline(images, anomalous, idx, &f);
        if baseline.abs() < 1e-10 {
            return 0.0;
        }
        ((current - baseline) / baseline).max(0.0)
    }

    /// Compute an absolute (additive) rise over the local baseline, for
    /// metrics that are already dimensionless fractions (dead-cell fraction,
    /// background spread) where a baseline of 0 makes relative change
    /// meaningless.
    pub(super) fn compute_additive_rise(
        &self,
        images: &[ImageMetrics],
        anomalous: &[bool],
        idx: usize,
        f: impl Fn(&ImageMetrics) -> Option<f64>,
    ) -> f64 {
        let current = match f(&images[idx]) {
            Some(v) => v,
            None => return 0.0,
        };
        let baseline = self.local_baseline(images, anomalous, idx, &f);
        (current - baseline).max(0.0)
    }

    /// Compute local baseline as the median of up to 5 preceding
    /// non-anomalous frames. Anomalous frames are skipped (looking back up to
    /// 15 frames) so that an ongoing problem does not become its own
    /// baseline; if no clean frame is found, fall back to the plain
    /// 5-preceding-frames median.
    fn local_baseline(
        &self,
        images: &[ImageMetrics],
        anomalous: &[bool],
        idx: usize,
        f: &impl Fn(&ImageMetrics) -> Option<f64>,
    ) -> f64 {
        let start = idx.saturating_sub(15);
        let mut vals: Vec<f64> = (start..idx)
            .rev()
            .filter(|&j| !anomalous.get(j).copied().unwrap_or(false))
            .filter_map(|j| f(&images[j]))
            .take(5)
            .collect();
        if vals.is_empty() {
            let start = idx.saturating_sub(5);
            vals = (start..idx).filter_map(|j| f(&images[j])).collect();
        }
        if vals.is_empty() {
            return f(&images[idx]).unwrap_or(0.0);
        }
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        vals[vals.len() / 2]
    }

    /// Check if a metric changed gradually over the last `window` frames.
    pub(super) fn is_gradual_change(
        &self,
        images: &[ImageMetrics],
        idx: usize,
        f: impl Fn(&ImageMetrics) -> Option<f64>,
        window: usize,
    ) -> bool {
        if idx < window {
            return false;
        }

        let mut consecutive_small = 0;
        for j in (idx - window + 1)..=idx {
            let prev = match f(&images[j - 1]) {
                Some(v) if v > 0.0 => v,
                _ => continue,
            };
            let curr = match f(&images[j]) {
                Some(v) => v,
                None => continue,
            };
            let rate = ((curr - prev) / prev).abs();
            if rate < self.config.sudden_change_rate {
                consecutive_small += 1;
            }
        }

        consecutive_small >= window - 1
    }
}

#[cfg(test)]
mod tests;
