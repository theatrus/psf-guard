//! Fingerprints of calibration files and of selections: what a master's
//! cache key is made from.

use super::master_build::BuiltMaster;
use super::schema::schema_exists;
use super::{
    overscan, twins, CalibrationFrame, CalibrationKind, CalibrationSelection, MASTER_CACHE_VERSION,
};
use anyhow::Result;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Every recorded calibration source with its fingerprint, for a prefilter
/// that wants to skip unchanged files without a header read. An unmigrated
/// catalog has no table and no frames.
pub fn known_calibration_fingerprints(
    conn: &Connection,
) -> Result<std::collections::HashMap<String, String>> {
    if !schema_exists(conn) {
        return Ok(Default::default());
    }
    let mut stmt =
        conn.prepare("SELECT source_path, source_fingerprint FROM psf_guard_calibration_frame")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut known = rows.flatten().collect::<HashMap<_, _>>();
    // Second copies of recorded frames, while the recorded file is there.
    known.extend(twins::skippable_twins(conn)?);
    Ok(known)
}

/// The path key and fingerprint `import_calibration_frames` would record for
/// this file now.
pub fn source_fingerprint(path: &Path) -> (String, String) {
    let (fingerprint, _, _) = file_fingerprint(path);
    (canonical_text(path), fingerprint)
}

pub(super) fn canonical_text(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

pub(super) fn file_fingerprint(path: &Path) -> (String, i64, String) {
    let canonical = canonical_text(path);
    let metadata = std::fs::metadata(path).ok();
    let size = metadata
        .as_ref()
        .and_then(|value| i64::try_from(value.len()).ok())
        .unwrap_or(0);
    let mtime_ns = metadata
        .and_then(|value| value.modified().ok())
        .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
        .map(|value| value.as_nanos().to_string())
        .unwrap_or_else(|| "0".into());
    let fingerprint = hex_digest(&format!("{canonical}\u{1f}{size}\u{1f}{mtime_ns}"));
    (fingerprint, size, mtime_ns)
}

/// The stray-light limit every screened dark master was built with before
/// the limit followed the rig's grading: one pixel spread of the quietest
/// input.
pub(super) const LEGACY_DARK_LEVEL_LIMIT: f32 = 1.0;

pub(super) fn source_set_hash(
    frames: &[CalibrationFrame],
    bias_dependency: Option<&BuiltMaster>,
    dark_dependency: Option<&BuiltMaster>,
    flat_star_masking: bool,
    dark_level_screening: Option<f32>,
    overscan: Option<&overscan::Overscan>,
) -> String {
    let mut values = frames
        .iter()
        .map(|frame| {
            let fingerprint = if frame.source_path.is_file() {
                file_fingerprint(&frame.source_path).0
            } else {
                frame.source_fingerprint.clone()
            };
            format!("{}:{fingerprint}", frame.frame_uuid)
        })
        .collect::<Vec<_>>();
    values.sort();
    if flat_star_masking {
        values.push("flat-star-masking=native-v1".into());
    }
    // A screened dark master leaves out inputs that caught stray light, so it
    // is a different master from the same frames than one built without the
    // screen (as every dark master was before the screen existed). Another
    // limit leaves out other inputs; masters screened at the first limit of
    // one pixel spread keep their keys.
    match dark_level_screening {
        Some(limit) if limit == LEGACY_DARK_LEVEL_LIMIT => {
            values.push("dark-level-screening=v1".into());
        }
        Some(limit) => values.push(format!("dark-level-screening=v1 limit={limit}")),
        None => {}
    }
    // A master from trimmed inputs is another master, and a new geometry
    // makes another one again. None adds nothing, so masters built before
    // overscan keep their keys.
    if overscan.is_some() {
        values.push(overscan::cache_key(overscan));
    }
    hex_digest(&format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
        MASTER_CACHE_VERSION,
        crate::hosted::SEIZA_STACKING_OUTPUT_VERSION,
        bias_dependency
            .map(|value| value.master_uuid.as_str())
            .unwrap_or("none"),
        dark_dependency
            .map(|value| value.master_uuid.as_str())
            .unwrap_or("none"),
        values.join("\u{1e}")
    ))
}

/// A selection as a key: equal for two lights whose frames, rules and
/// masking are the same, with each file as it stands on disk.
pub fn selection_hash(selection: &CalibrationSelection, flat_star_masking: bool) -> String {
    selection_hash_with(selection, flat_star_masking, &mut current_file_fingerprint)
}

/// A file's fingerprint as it stands, or `None` when nothing is there.
pub(super) fn current_file_fingerprint(path: &Path) -> Option<String> {
    path.is_file().then(|| file_fingerprint(path).0)
}

/// [`selection_hash`], asking `current` for each file's fingerprint.
pub(super) fn selection_hash_with(
    selection: &CalibrationSelection,
    flat_star_masking: bool,
    current: &mut dyn FnMut(&Path) -> Option<String>,
) -> String {
    let mut values = Vec::new();
    for (kind, frames) in [
        (CalibrationKind::Bias, &selection.bias),
        (CalibrationKind::Dark, &selection.dark),
        (CalibrationKind::DarkFlat, &selection.dark_flat),
        (CalibrationKind::Flat, &selection.flat),
    ] {
        for frame in frames {
            let current_fingerprint =
                current(&frame.source_path).unwrap_or_else(|| frame.source_fingerprint.clone());
            values.push(format!(
                "{}:{}:{}",
                kind.as_str(),
                frame.frame_uuid,
                current_fingerprint
            ));
        }
    }
    values.sort();
    if flat_star_masking && selection.flat.iter().any(|frame| !frame.is_master) {
        values.push("flat-star-masking=native-v1".into());
    }
    // Settings that change which frames a master takes beyond the selection
    // itself — the complete night, the dark choice, the flat session — key
    // the stack too. Only when they differ from the defaults, so a stack
    // nobody tuned keeps the key it always had.
    if !values.is_empty()
        && let Some(rules) = selection.rules.matching_digest()
    {
        values.push(format!("calibration-rules={rules}"));
    }
    // A rig's overscan setting trims every frame of its readout, so a new
    // setting is another calibration from the same frames. Read from the
    // frames' recorded camera, size and binning, not their files.
    if let Some(setting) = [
        &selection.bias,
        &selection.dark,
        &selection.dark_flat,
        &selection.flat,
    ]
    .into_iter()
    .flatten()
    .find_map(overscan::rig_setting_for_frame)
    {
        values.push(overscan::cache_key(Some(&setting.geometry())));
    }
    // A flat carried across a measured change is another flat from the same
    // frames. Which frames a change leaves a light already shows in the
    // candidates above.
    if let Some(correction) = selection.flat_basis.correction() {
        values.push(format!("flat-correction={}", correction.key));
    }
    if values.is_empty() {
        "none".into()
    } else {
        hex_digest(&values.join("\u{1e}"))
    }
}

pub(super) fn hex_digest(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests;
