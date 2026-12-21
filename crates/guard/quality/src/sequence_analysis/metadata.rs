//! Reading a frame's metrics from its stored metadata, and telling one
//! instrument's frames from another's.

use super::stars::StarMeasure;
use super::{ImageMetrics, PixelDomain};
use psf_stacking::ids::ImageId;

/// Parse image metrics from an AcquiredImage's metadata JSON.
fn metadata_value_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(value) if !value.is_empty() => Some(value.clone()),
        serde_json::Value::Number(value) => Some(value.to_string()),
        serde_json::Value::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}

fn canonical_number_text(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    let mut text = format!("{value:.6}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".to_string();
    }
    Some(text)
}

fn capture_value_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Number(value) => value.as_f64().and_then(canonical_number_text),
        serde_json::Value::String(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                None
            } else if let Ok(number) = trimmed.parse::<f64>() {
                canonical_number_text(number)
            } else {
                Some(trimmed.to_ascii_lowercase())
            }
        }
        _ => None,
    }
}

fn capture_binning_text(value: &serde_json::Value) -> Option<String> {
    let raw = capture_value_text(value)?;
    if let Ok(number) = raw.parse::<f64>() {
        let side = canonical_number_text(number)?;
        return Some(format!("{side}x{side}"));
    }
    let compact = raw.replace(char::is_whitespace, "");
    let (left, right) = compact.split_once('x')?;
    let left = canonical_number_text(left.parse().ok()?)?;
    let right = canonical_number_text(right.parse().ok()?)?;
    Some(format!("{left}x{right}"))
}

fn capture_profile_from_metadata(metadata: &serde_json::Value) -> Option<String> {
    let exposure = capture_value_text(&metadata["ExposureDuration"])
        .or_else(|| capture_value_text(&metadata["ExposureTime"]))
        .or_else(|| capture_value_text(&metadata["EXPTIME"]));
    let gain = capture_value_text(&metadata["Gain"]);
    let offset = capture_value_text(&metadata["Offset"]);
    let binning = capture_binning_text(&metadata["Binning"]).or_else(|| {
        let x = capture_value_text(&metadata["XBINNING"])?;
        let y = capture_value_text(&metadata["YBINNING"])?;
        Some(format!("{x}x{y}"))
    });
    // Target Scheduler's `ReadoutMode` is a number. N.I.N.A. spells the mode
    // as a name, which import keeps under its own key so the two modes of
    // one camera still fall into separate capture profiles.
    let readout = capture_value_text(&metadata["ReadoutMode"])
        .or_else(|| capture_value_text(&metadata["ReadoutModeName"]));
    let roi = capture_value_text(&metadata["ROI"]);
    if exposure.is_none()
        && gain.is_none()
        && offset.is_none()
        && binning.is_none()
        && readout.is_none()
        && roi.is_none()
    {
        return None;
    }
    Some(format!(
        "exposure={}|gain={}|offset={}|binning={}|readout={}|roi={}",
        exposure.as_deref().unwrap_or("?"),
        gain.as_deref().unwrap_or("?"),
        offset.as_deref().unwrap_or("?"),
        binning.as_deref().unwrap_or("?"),
        readout.as_deref().unwrap_or("?"),
        roi.as_deref().unwrap_or("?"),
    ))
}

/// The instrument a light was captured with, as a catalog row records it:
/// its Target Scheduler profile, the N.I.N.A. equipment profile, trimmed and
/// lower-cased. `None` when the row names none.
pub fn instrument_of(profile_id: Option<&str>) -> Option<String> {
    profile_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_ascii_lowercase)
}

/// Whether a set of frames holds two or more instruments, the only case in
/// which they are compared apart. Target Scheduler added `profileId` as a
/// nullable column with no backfill, so one rig's long project mixes rows
/// with no profile and rows with one; with a single profile in the set,
/// those rows still belong to it.
pub fn instruments_differ<'a>(instruments: impl IntoIterator<Item = Option<&'a str>>) -> bool {
    let mut first: Option<&str> = None;
    for instrument in instruments.into_iter().flatten() {
        match first {
            None => first = Some(instrument),
            Some(seen) if seen != instrument => return true,
            Some(_) => {}
        }
    }
    false
}

/// The frames of one target and filter as the analyzer compares them. When
/// they hold two or more instruments, each frame's instrument joins its
/// capture profile, so two rigs merged into one catalog by Sync, at the same
/// exposure, gain and binning, fall into separate sessions and rollup
/// groups. Otherwise every instrument is cleared and the set scores exactly
/// as it would without them. A frame with no instrument in a set of several
/// stays apart from all of them: nothing says which rig took it.
///
/// The profile id stands in for the camera and telescope the calibration
/// library tells rigs apart by: catalog rows do not record those, and reading
/// every light's header would be too slow for scoring.
pub(super) fn settle_instruments(images: &[ImageMetrics]) -> Vec<ImageMetrics> {
    let differ = instruments_differ(images.iter().map(|image| image.instrument.as_deref()));
    images
        .iter()
        .cloned()
        .map(|mut image| {
            if !differ {
                image.instrument = None;
            } else if let (Some(profile), Some(instrument)) =
                (image.capture_profile.as_mut(), image.instrument.as_deref())
            {
                profile.push_str("|instrument=");
                profile.push_str(instrument);
            }
            image
        })
        .collect()
}

/// [`extract_metrics_from_metadata`] for a catalog row, with the instrument
/// it was captured with ([`instrument_of`]). The analyzer compares
/// instruments apart only where a set holds several ([`settle_instruments`]).
pub fn extract_light_metrics(image: &psf_stacking::models::AcquiredImage) -> ImageMetrics {
    let mut metrics = extract_metrics_from_metadata(image.id, &image.metadata, image.acquired_date);
    metrics.instrument = instrument_of(image.profile_id.as_deref());
    metrics
}

pub fn extract_metrics_from_metadata(
    image_id: ImageId,
    metadata_json: &str,
    acquired_date: Option<i64>,
) -> ImageMetrics {
    let metadata: serde_json::Value =
        serde_json::from_str(metadata_json).unwrap_or(serde_json::Value::Null);

    // Use acquireddate (i64 from DB) as primary sort key; fall back to parsing
    // ExposureStartTime from metadata JSON if acquireddate is NULL
    let timestamp = acquired_date.or_else(|| {
        metadata["ExposureStartTime"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp())
    });

    let star_count = metadata["DetectedStars"]
        .as_f64()
        .or_else(|| metadata["DetectedStars"].as_i64().map(|v| v as f64));

    let hfr = metadata["HFR"].as_f64();

    // Values PSF Guard's own scan wrote back into the metadata (header-first
    // imports) are the scan's scale, not the capture software's. A source
    // recorded without its field list owns both, as in early write-backs.
    let written_back: Vec<&str> = match metadata["PsfGuardQualityFields"].as_array() {
        Some(fields) => fields
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect(),
        None if metadata["PsfGuardQualitySource"].is_string() => vec!["DetectedStars", "HFR"],
        None => Vec::new(),
    };
    let (star_count, hfr, scan_stars) = if written_back.contains(&"DetectedStars") {
        let scan_hfr = written_back.contains(&"HFR").then_some(hfr).flatten();
        (
            None,
            if written_back.contains(&"HFR") {
                None
            } else {
                hfr
            },
            Some(StarMeasure {
                star_count,
                hfr: scan_hfr,
            }),
        )
    } else if written_back.contains(&"HFR") {
        // The scan's HFR beside the capture software's count would mix
        // scales within one frame; leave the HFR out instead.
        (star_count, None, None)
    } else {
        (star_count, hfr, None)
    };

    let eccentricity = metadata["Eccentricity"].as_f64();
    let snr = metadata["SNR"].as_f64();

    // Background can be stored under several keys
    let background = metadata["Background"]
        .as_f64()
        .or_else(|| metadata["Median"].as_f64());

    // Spatial metrics are only present when computed by psf-guard itself
    // (N.I.N.A. does not produce them).
    let dead_cell_fraction = metadata["DeadCellFraction"].as_f64();
    let bg_cell_spread = metadata["BgCellSpread"].as_f64();

    ImageMetrics {
        image_id,
        pixel_domain: PixelDomain::Raw,
        timestamp,
        session_id: metadata_value_text(&metadata["SessionId"])
            .or_else(|| metadata_value_text(&metadata["SessionID"])),
        capture_profile: capture_profile_from_metadata(&metadata),
        instrument: None,
        star_count,
        hfr,
        eccentricity,
        snr,
        background,
        // Target Scheduler records CameraTemp; PSF Guard's own quality
        // backfill writes Temperature.
        camera_temp: metadata["CameraTemp"]
            .as_f64()
            .or_else(|| metadata["Temperature"].as_f64()),
        camera_target_temp: metadata["CameraTargetTemp"].as_f64(),
        dead_cell_fraction,
        bg_cell_spread,
        transparency: metadata["Transparency"].as_f64(),
        extinction_cell_fraction: metadata["ExtinctionCellFraction"].as_f64(),
        star_cell_drop_fraction: None,
        bg_cell_rise_fraction: None,
        bg_cell_fall_fraction: None,
        bg_glow_max: None,
        astrometry: None,
        satellite: None,
        spatial_evidence: None,
        scan_stars,
        own_stars: None,
        stars: None,
        fallback_stars: None,
    }
}

#[cfg(test)]
mod tests;
