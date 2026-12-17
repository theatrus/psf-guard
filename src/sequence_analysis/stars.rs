//! A frame's star count and HFR from each source that measured them, and
//! the choice of one source for a comparison.

use super::limits::prepend_detail;
use super::{ImageMetrics, ImageQualityResult, PixelDomain};
use psf_stacking::stacking::StarSource;
use serde::{Deserialize, Serialize};

/// Stars a second measurement must find to overrule one that found none.
/// Fewer is close enough to zero to agree with it.
pub const CORROBORATING_STARS: f64 = 20.0;

/// A star count and the HFR measured with it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct StarMeasure {
    pub star_count: Option<f64>,
    pub hfr: Option<f64>,
}

/// A frame's star count and HFR from each source that measured them, and
/// which source each check used, for the UI to show both values and mark
/// the one in use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct FrameStars {
    /// What the capture software recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub capture: Option<StarMeasure>,
    /// What PSF Guard's quality scan measured. A failed scan has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scan: Option<StarMeasure>,
    /// The source the Min stars limit and the zero-star cap read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub star_count_source: Option<StarSource>,
    /// The source the Max HFR limit reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hfr_source: Option<StarSource>,
    /// The source every frame of the set is compared on, for each value.
    pub compared_on: ComparedOn,
}

/// The source a set's frames are compared on, chosen for star counts and
/// HFR apart: a source with only one of the two must not cost the set the
/// other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct ComparedOn {
    pub star_count: StarSource,
    pub hfr: StarSource,
}

/// The frames of each pixel domain, raw first. A set with one domain comes
/// back whole.
pub(super) fn split_by_pixel_domain(images: &[ImageMetrics]) -> Vec<Vec<ImageMetrics>> {
    let (raw, calibrated): (Vec<ImageMetrics>, Vec<ImageMetrics>) = images
        .iter()
        .cloned()
        .partition(|image| image.pixel_domain == PixelDomain::Raw);
    [raw, calibrated]
        .into_iter()
        .filter(|domain| !domain.is_empty())
        .collect()
}

/// One set of frames per instrument, so two rigs' frames interleaved in time
/// form two runs of sessions rather than one frame each. Instruments are
/// settled first ([`settle_instruments`]): a set with one profile, or none,
/// is one set.
pub(super) fn split_by_instrument(images: &[ImageMetrics]) -> Vec<Vec<ImageMetrics>> {
    let mut sets: Vec<(Option<String>, Vec<ImageMetrics>)> = Vec::new();
    for image in images {
        match sets.iter_mut().find(|(key, _)| *key == image.instrument) {
            Some((_, set)) => set.push(image.clone()),
            None => sets.push((image.instrument.clone(), vec![image.clone()])),
        }
    }
    sets.into_iter().map(|(_, set)| set).collect()
}

/// Pick one source of star counts, and one of HFR, for a set of frames that
/// will be compared. The quality scan and the capture software count on
/// different scales (HocusFocus and N.I.N.A.'s own detector differ
/// several-fold, and a rig's settings can change between nights), so a
/// reference drawn from a mix scores every frame of the other kind as lost
/// stars.
///
/// For each value, the preferred source is used when at least as many
/// frames have it from that source as have it only from the other; a frame
/// without it, such as one waiting for its scan, is then left unmeasured,
/// which the scoring renormalizes around, so a new arrival does not flip
/// the whole set's scale. A failed scan counts on neither side, so a rig
/// whose every scan fails is scored on the capture software's values. The
/// cost: a frame that can never be scanned (its file offline) loses its star
/// dimension once most of its target is scanned. Otherwise the other source
/// is used for every frame.
///
/// Each frame also keeps its own measurement in `own_stars`, for the checks
/// that judge a frame alone: each value from the preferred source when it
/// has one, else from the other. `stars` records both sources and which one
/// each value came from. An HFR of zero or less is no measurement.
/// Idempotent.
pub fn choose_star_source(images: &[ImageMetrics], prefer: StarSource) -> Vec<ImageMetrics> {
    if images.iter().all(|image| image.own_stars.is_some()) {
        return images.to_vec();
    }
    let measured = |hfr: Option<f64>| hfr.filter(|hfr| hfr.is_finite() && *hfr > 0.0);
    let capture_of = |image: &ImageMetrics| StarMeasure {
        star_count: image.star_count,
        hfr: measured(image.hfr),
    };
    let scan_of = |image: &ImageMetrics| {
        image.scan_stars.map(|scan| StarMeasure {
            star_count: scan.star_count,
            hfr: measured(scan.hfr),
        })
    };
    let compare_on = |value: fn(&StarMeasure) -> Option<f64>| {
        let has = |source: StarSource, image: &ImageMetrics| match source {
            StarSource::Scan => scan_of(image).is_some_and(|scan| value(&scan).is_some()),
            StarSource::Capture => value(&capture_of(image)).is_some(),
        };
        let only = |source: StarSource, image: &ImageMetrics| match source {
            StarSource::Scan => has(StarSource::Scan, image) && !has(StarSource::Capture, image),
            // A failed scan is still a scan: such a frame is not one the
            // capture software alone measured.
            StarSource::Capture => image.scan_stars.is_none() && has(StarSource::Capture, image),
        };
        let tally =
            |test: &dyn Fn(&ImageMetrics) -> bool| images.iter().filter(|i| test(i)).count();
        let preferred = tally(&|image| has(prefer, image));
        let other = tally(&|image| has(prefer.other(), image));
        let other_only = tally(&|image| only(prefer.other(), image));
        if preferred == 0 && other > 0 || preferred < other_only {
            prefer.other()
        } else {
            prefer
        }
    };
    let compared_on = ComparedOn {
        star_count: compare_on(|m| m.star_count),
        hfr: compare_on(|m| m.hfr),
    };
    images
        .iter()
        .cloned()
        .map(|mut image| {
            let capture = capture_of(&image);
            let scan =
                scan_of(&image).filter(|scan| scan.star_count.is_some() || scan.hfr.is_some());
            image.scan_stars = None;
            let measure = |source: StarSource| match source {
                StarSource::Scan => scan.unwrap_or_default(),
                StarSource::Capture => capture,
            };
            let pick = |value: fn(&StarMeasure) -> Option<f64>| {
                [prefer, prefer.other()]
                    .into_iter()
                    .find_map(|source| value(&measure(source)).map(|v| (source, v)))
            };
            let star_count = pick(|m| m.star_count);
            let hfr = pick(|m| m.hfr);
            image.star_count = measure(compared_on.star_count).star_count;
            image.hfr = measure(compared_on.hfr).hfr;
            image.own_stars = Some(StarMeasure {
                star_count: star_count.map(|(_, v)| v),
                hfr: hfr.map(|(_, v)| v),
            });
            image.stars = Some(FrameStars {
                capture: (capture.star_count.is_some() || capture.hfr.is_some()).then_some(capture),
                scan,
                star_count_source: star_count.map(|(source, _)| source),
                hfr_source: hfr.map(|(source, _)| source),
                compared_on,
            });
            image
        })
        .collect()
}

/// A frame's own star count and HFR, whichever source the set scores on.
pub(super) fn own_stars(image: &ImageMetrics) -> StarMeasure {
    image.own_stars.unwrap_or(StarMeasure {
        star_count: image.star_count,
        hfr: image.hfr,
    })
}

/// Say where a frame's stars came from when N.I.N.A. Fast found none and
/// HocusFocus's count stood in, so a low score reads as a poor frame, not a
/// failed measurement. Only when scoring used the scan's count: with the
/// capture software's in use, the stand-in decided nothing.
pub(super) fn note_fallback_stars(result: &mut ImageQualityResult, image: &ImageMetrics) {
    let Some(stars) = image.fallback_stars.and_then(|stars| stars.star_count) else {
        return;
    };
    let scan_used = image.stars.is_some_and(|sources| {
        sources.star_count_source == Some(StarSource::Scan)
            || sources.compared_on.star_count == StarSource::Scan
    });
    if !scan_used {
        return;
    }
    let hfr = image
        .fallback_stars
        .and_then(|stars| stars.hfr)
        .map(|hfr| format!(" at HFR {hfr:.2} on its own scale"))
        .unwrap_or_default();
    prepend_detail(
        &mut result.details,
        &format!("N.I.N.A. Fast found no stars; HocusFocus found {stars:.0}{hfr}, used instead."),
    );
}

#[cfg(test)]
mod tests;
