//! A project's calibration report: what calibrated each night and filter,
//! which lights went uncalibrated, and why nearer frames were not used.

use super::catalog::query_kind;
use super::explain::flat_near_miss_in;
use super::matching::{
    calibration_gaps, coherent_master_subset, library_light, light_signature,
    nearest_master_flat_at, sensor_matches, GapJudge, LibrarySnapshot,
};
use super::rules::SetBy;
use super::{
    CalibrationFrame, CalibrationKind, CalibrationSelection, Check, CheckMode,
    ExternalMasterPolicy, LightNightSplit, LightNights, Nights, Rules, SettingKey, ValidDirection,
    MIN_MASTER_FRAMES,
};
use crate::catalog_access::{CatalogAccess, CatalogSteps};
use crate::frame_headers::FrameMeta;
use crate::ids::{ImageId, ProjectId};
use anyhow::{Context, Result};
use rusqlite::Connection;
use seiza_calibration::library::matching::{
    dark_within_reach, exposure_matches, frame_signature, rotation_gap, temperature_admits,
    validity_admits, Signature,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

/// How one project's lights are covered by the calibration library: what
/// matches, how old it is, and whether each night has its own flats.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProjectCalibrationReport {
    /// One entry per night of lights, newest first.
    pub nights: Vec<CalibrationNightReport>,
    /// Library-wide matching summary per kind, across every light
    /// configuration the project uses.
    pub kinds: Vec<CalibrationKindSummary>,
    pub warnings: Vec<String>,
    /// Lights whose file was not found in the image directories; the
    /// report is built from the lights that resolve.
    pub lights_missing_files: usize,
    /// The project's rejected lights. The report leaves them out unless it
    /// was asked to include them.
    pub rejected_lights: usize,
    /// Whether the report counts the rejected lights.
    pub rejected_included: bool,
    /// Where this catalog's nights split, in seconds after 00:00 UTC, so a
    /// link can open one night's lights.
    pub night_boundary_seconds: i64,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalibrationKindSummary {
    /// `bias`, `dark`, `dark_flat`, or `flat`.
    pub kind: String,
    /// Distinct matching frames across the whole project.
    pub matching_frames: usize,
    /// Distinct capture days those frames span (night-of, newest first).
    pub sessions: Vec<String>,
    pub newest_at: Option<i64>,
    pub oldest_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalibrationNightReport {
    /// The imaging night (the date twelve hours before the exposures, so a
    /// session spanning midnight stays one night).
    pub night: String,
    pub lights: usize,
    pub filters: Vec<CalibrationNightFilter>,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalibrationNightFilter {
    pub filter: String,
    pub lights: usize,
    pub bias_frames: usize,
    pub dark_frames: usize,
    /// Nearest matching dark's distance from this night, in days.
    pub dark_age_days: Option<f64>,
    /// What a dark master would build from: its frames, and the nights they
    /// span. `dark_frames` counts every matching dark within reach.
    pub dark_master_frames: usize,
    pub dark_master_nights: usize,
    pub dark_flat_frames: usize,
    pub flat_frames: usize,
    /// The imaging night of the nearest flat that would feed the master.
    pub flat_session: Option<String>,
    /// That flat's elapsed distance from the representative light, in days.
    pub flat_age_days: Option<f64>,
    /// Whether a contributing flat is within 24 hours of the representative light.
    pub nightly_flats: bool,
    /// Kinds with no matching frames at all for this configuration.
    pub missing: Vec<String>,
    /// With no flat matching, the flat that would have but for the rotator
    /// angle: the nearest such angle, and how far it is off.
    pub flat_near_miss: Option<FlatNearMiss>,
    /// Raw flats nearer this night than the ones it would use, nearest first,
    /// and why a stack leaves them out. Empty with nightly flats.
    pub flats_not_used: Vec<FlatsNotUsed>,
    /// Masters from other software for this camera and sensor (and, for a
    /// flat, this filter): which this night would use, and why the others
    /// do not match.
    pub external_masters: Vec<ExternalMasterNote>,
    /// Why this night's lights cannot be calibrated properly, when they
    /// cannot (see [`calibration_gap`]).
    pub cannot_calibrate: Option<String>,
}

/// One light a stack would leave out because it cannot be calibrated.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UncalibratedLight {
    pub image_id: ImageId,
    pub filter: String,
    pub night: String,
    pub reason: String,
}

/// Every light of a project that cannot be calibrated, ready to reject.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProjectCalibrationGaps {
    pub lights: Vec<UncalibratedLight>,
    /// Lights read, rejected ones aside.
    pub checked: usize,
    /// Lights whose file was not found, so could not be read.
    pub missing_files: usize,
    /// Identifies this exact list, so rejecting it can refuse a list that
    /// changed after it was shown.
    pub digest: String,
    /// Where this catalog's nights split, in seconds after 00:00 UTC, so a
    /// link can open one night's lights.
    pub night_boundary_seconds: i64,
}

/// Read every light of a project that is not already rejected and match it
/// against the library as a stack would, keeping the ones a stack leaves
/// out. One header read and one selection per light. The catalog is read in
/// one step before the headers, so no reader waits on storage.
pub fn project_calibration_gaps(
    access: &dyn CatalogAccess,
    project_id: ProjectId,
    directory_tree: &crate::directory_tree::DirectoryTree,
    nights_view: Option<LightNightSplit>,
) -> Result<ProjectCalibrationGaps> {
    let (rows, light_nights, judge) = access.read_step(|conn| {
        let rows = crate::db::images::query_scoped(
            &crate::db::Database::new(conn),
            None,
            Some(project_id),
            None,
            None,
            0,
        )
        .context("querying project lights")?;
        let nights = Nights::load(conn);
        // Lights are named by the night Images groups them in: their
        // profile's rig's local noon.
        let light_nights = LightNights::from_nights(conn, &nights, nights_view);
        // The library is read once, not once a light.
        let judge = GapJudge::load(conn)?;
        Ok((rows, light_nights, judge))
    })?;
    let boundary = project_night_boundary(&rows, &light_nights);
    let mut lights = Vec::new();
    let (mut checked, mut missing_files) = (0usize, 0usize);
    for (image, _project, _target) in &rows {
        if image.grading_status == 2 {
            continue;
        }
        let Some(path) = crate::utils::extract_filename(&image.metadata)
            .and_then(|basename| directory_tree.find_file_first(&basename).cloned())
        else {
            missing_files += 1;
            continue;
        };
        checked += 1;
        let meta = crate::frame_headers::read_frame_meta(&path);
        if let Some(reason) = judge.gap(&meta)? {
            lights.push(UncalibratedLight {
                image_id: image.id,
                filter: image.filter_name.clone(),
                night: image
                    .acquired_date
                    .map(|at| light_nights.night_of(image.profile_id.as_deref(), at))
                    .unwrap_or_else(|| "unknown".into()),
                reason,
            });
        }
    }
    lights.sort_by(|left, right| {
        right
            .night
            .cmp(&left.night)
            .then_with(|| left.filter.cmp(&right.filter))
            .then_with(|| left.image_id.cmp(&right.image_id))
    });
    // In image order, not the night order shown: the digest names which
    // lights would be rejected and why, whichever split names their nights.
    let mut hashed: Vec<&_> = lights.iter().collect();
    hashed.sort_by_key(|light| light.image_id);
    let mut hasher = Sha256::new();
    for light in hashed {
        hasher.update(light.image_id.to_le_bytes());
        hasher.update(light.reason.as_bytes());
        hasher.update(b"\0");
    }
    let digest = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(ProjectCalibrationGaps {
        lights,
        checked,
        missing_files,
        digest,
        night_boundary_seconds: boundary,
    })
}

/// One master built by other software, against one night's lights.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationExternalMaster"))]
pub struct ExternalMasterNote {
    /// `bias`, `dark` or `flat`.
    #[cfg_attr(feature = "ts", ts(type = "'bias' | 'dark' | 'flat'"))]
    pub kind: String,
    pub file: String,
    /// It matches these lights.
    pub matches: bool,
    /// A stack would calibrate with it, under the external-master setting.
    pub used: bool,
    /// Why it does not match, in the readings that disagree.
    pub reason: Option<String>,
}

/// A flat refused only for its rotator angle.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationFlatNearMiss"))]
pub struct FlatNearMiss {
    pub filter: Option<String>,
    pub flat_rotation_deg: f64,
    pub light_rotation_deg: f64,
    /// The smaller way round between the two angles.
    pub off_by_deg: f64,
    /// The largest difference matching accepts.
    pub tolerance_deg: f64,
    /// The night those flats were shot, and how many share that angle.
    pub session: Option<String>,
    pub frames: usize,
}

/// Raw flats from one night that a light does not use, and the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationFlatsNotUsed"))]
pub struct FlatsNotUsed {
    pub night: String,
    pub frames: usize,
    pub reason: String,
}

/// Every external master for this light's camera and sensor size, with
/// whether it matches, whether a stack would use it, and the readings that
/// rule it out. A flat master for another filter is left out: that is a
/// different flat, not a near miss.
pub(super) fn external_master_notes(
    conn: &Connection,
    light: &FrameMeta,
    selected: &CalibrationSelection,
) -> Result<Vec<ExternalMasterNote>> {
    let rules = &selected.rules;
    let light_signature = light_signature(light);
    let mut notes = Vec::new();
    for kind in [
        CalibrationKind::Bias,
        CalibrationKind::Dark,
        CalibrationKind::Flat,
    ] {
        let chosen = match kind {
            CalibrationKind::Bias => &selected.bias,
            CalibrationKind::Dark => &selected.dark,
            _ => &selected.flat,
        };
        // The same choice a stack makes, so "used" means what the stack does.
        let used_uuid = seiza_calibration::library::adopted_master(
            kind,
            chosen,
            &selected.flat_held_back,
            rules,
        )
        .map(|frame| frame.frame_uuid.clone());
        for candidate in query_kind(conn, kind)? {
            if !candidate.is_master {
                continue;
            }
            let signature = frame_signature(&candidate);
            if !same_camera(&light_signature, &signature)
                || (kind == CalibrationKind::Flat
                    && !same_flat_filter(&light_signature, &signature, rules))
            {
                continue;
            }
            let matches = chosen
                .iter()
                .any(|frame| frame.frame_uuid == candidate.frame_uuid);
            let reason = (!matches).then(|| {
                stale_flat_master(light, &candidate, rules)
                    .unwrap_or_else(|| refusal(light, &light_signature, &candidate, rules))
            });
            let file = candidate
                .source_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            notes.push(ExternalMasterNote {
                kind: kind.as_str().to_string(),
                file,
                matches,
                used: used_uuid.as_deref() == Some(candidate.frame_uuid.as_str()),
                reason,
            });
        }
    }
    Ok(notes)
}

/// Why selection left out a flat master that otherwise matches the light:
/// under the Prefer policy, a master past the flat age limit gives way to
/// raw flats that can build a master. `None` for any other master.
fn stale_flat_master(
    light: &FrameMeta,
    candidate: &CalibrationFrame,
    rules: &Rules,
) -> Option<String> {
    let limit = rules.flat_max_age_days;
    if candidate.kind != CalibrationKind::Flat
        || rules.external_masters != ExternalMasterPolicy::Prefer
        || !limit.is_finite()
        || candidate.kept_out.is_some()
        || !validity_admits(candidate, light.timestamp)
        || !sensor_matches(light, candidate, rules)
        || !seiza_calibration::library::matching::flat_matches(
            &library_light(light),
            candidate,
            rules,
        )
    {
        return None;
    }
    let age = candidate.captured_at?.abs_diff(light.timestamp?) as f64 / 86_400.0;
    if age <= limit {
        return None;
    }
    let by = rules
        .who_set(SettingKey::FlatMaxAgeDays)
        .map(|by| format!(" {by}"))
        .unwrap_or_default();
    Some(format!(
        "{age:.0} days from the light, past the {limit:.0}-day flat age limit{by}; raw flats build a master instead"
    ))
}

/// Why a frame of the library does not calibrate this light, in the
/// readings that disagree and the limits they crossed. Asked only of frames
/// the selection left out.
pub(super) fn refusal(
    light: &FrameMeta,
    light_signature: &Signature,
    candidate: &CalibrationFrame,
    rules: &Rules,
) -> String {
    let candidate_signature = frame_signature(candidate);
    let (light_seiza, frame_seiza) = (&light_signature.seiza, &candidate_signature.seiza);
    if candidate.is_master && rules.external_masters == ExternalMasterPolicy::Ignore {
        let by = rules
            .who_set(SettingKey::ExternalMasters)
            .map(|by| format!(" ({by})"))
            .unwrap_or_default();
        return format!("masters from other software are ignored{by}");
    }
    if candidate.kind == CalibrationKind::Dark && !rules.use_darks {
        return format!(
            "darks are not used ({})",
            rules
                .who_set(SettingKey::UseDarks)
                .unwrap_or_else(|| "set for this rig".into())
        );
    }
    if let Some(why) = &candidate.kept_out {
        return format!("kept out: {why}");
    }
    if !validity_admits(candidate, light.timestamp) {
        return match candidate.valid_direction {
            Some(ValidDirection::Forward) => "marked for lights after it".to_string(),
            _ => "marked for lights before it".to_string(),
        };
    }
    if !sensor_matches(light, candidate, rules) {
        let gain_may_differ = candidate.is_master
            && candidate.dark_subtracted
            && candidate.kind == CalibrationKind::Flat;
        if gain_may_differ && rules.allow_flat_gain_offset_mismatch {
            // Gain and offset are let go: what else is not.
            let mut at_its_gain = light_seiza.clone();
            at_its_gain.gain = frame_seiza.gain;
            at_its_gain.offset = frame_seiza.offset;
            return seiza_calibration::describe_sensor_mismatch(&at_its_gain, frame_seiza);
        }
        let mismatch = seiza_calibration::describe_sensor_mismatch(light_seiza, frame_seiza);
        // A flat master kept out by its gain and offset alone, whose optics
        // match too: name the setting that would let it serve.
        if gain_may_differ {
            let mut lenient = rules.clone();
            lenient.allow_flat_gain_offset_mismatch = true;
            if sensor_matches(light, candidate, &lenient)
                && seiza_calibration::library::matching::flat_matches(
                    &library_light(light),
                    candidate,
                    &lenient,
                )
            {
                let setting = SettingKey::AllowFlatGainOffsetMismatch.field().label;
                return format!("{mismatch} (turn on \"{setting}\" to use it)");
            }
        }
        return mismatch;
    }
    match candidate.kind {
        CalibrationKind::Dark => {
            let mut reasons = Vec::new();
            if !exposure_matches(light.exposure_s, candidate.exposure_s) {
                reasons.push(seiza_calibration::describe_value(
                    "exposure",
                    light.exposure_s,
                    candidate.exposure_s,
                    "s",
                ));
            }
            if !temperature_admits(light.camera_temp, candidate, rules) {
                reasons.push(temperature_refusal(
                    light.camera_temp,
                    candidate.camera_temp,
                    rules,
                ));
            }
            if !dark_within_reach(candidate, light.timestamp, rules) {
                let by = rules
                    .who_set(SettingKey::DarkReachDays)
                    .map(|by| format!(" ({by})"))
                    .unwrap_or_default();
                reasons.push(format!(
                    "shot more than {:.0} days from the lights{by}",
                    rules.dark_reach_days
                ));
            }
            if reasons.is_empty() {
                "does not match".to_string()
            } else {
                reasons.join("; ")
            }
        }
        CalibrationKind::Flat => {
            let mut reason = seiza_calibration::describe_optics_mismatch(
                light_seiza,
                frame_seiza,
                &rules.tolerances(),
            );
            let set: Vec<String> = [
                SettingKey::RotationToleranceDeg,
                SettingKey::FocalLengthToleranceMm,
            ]
            .into_iter()
            .filter_map(|key| {
                let by = rules.who_set(key)?;
                let spec = key.field();
                Some(format!(
                    "{} {} {by}",
                    spec.label.to_lowercase(),
                    spec.describe(rules.value(key))
                ))
            })
            .collect();
            if !set.is_empty() {
                reason.push_str(&format!(" ({})", set.join("; ")));
            }
            reason
        }
        _ => "does not match".to_string(),
    }
}

/// A dark refused for its temperature: how far it sits from the light and
/// the limit it crossed. "dark is 3.2 °C warmer than the light (limit 2 °C,
/// set for SpaceCat61 · ASI2600MM Pro)".
fn temperature_refusal(light: Option<f64>, dark: Option<f64>, rules: &Rules) -> String {
    match (light, dark) {
        (Some(light), Some(dark)) => {
            let apart = dark - light;
            let way = if apart >= 0.0 { "warmer" } else { "colder" };
            let limit = rules.dark_temperature_c;
            let by = rules.who_set_suffix(SettingKey::DarkTemperatureToleranceC);
            format!(
                "dark is {:.1} °C {way} than the light (limit {} °C{by})",
                apart.abs(),
                (limit * 10.0).round() / 10.0
            )
        }
        _ => seiza_calibration::describe_value("temperature", light, dark, "C"),
    }
}

/// How many groups of nearer flats a night lists.
const FLATS_NOT_USED_LISTED: usize = 3;

/// Raw flats for this camera and filter nearer the light than `used_at`,
/// the date of the flats it uses, grouped by night and reason, nearest
/// first. With no date, the nearest flats the library has. Flats nearer
/// than the nearest used flat are, by that, not used.
fn nearer_flats_not_used(
    flats: &[CalibrationFrame],
    light: &FrameMeta,
    light_at: i64,
    selected: &CalibrationSelection,
    used_at: Option<i64>,
    nights: &Nights,
) -> Vec<FlatsNotUsed> {
    let light_signature = light_signature(light);
    let reach = used_at.map(|at| at.abs_diff(light_at));
    let mut nearer: Vec<(u64, i64, &CalibrationFrame)> = flats
        .iter()
        .filter(|flat| !flat.is_master)
        .filter_map(|flat| {
            let at = flat.captured_at?;
            let gap = at.abs_diff(light_at);
            reach
                .is_none_or(|reach| gap < reach)
                .then_some((gap, at, flat))
        })
        .filter(|(_, _, flat)| {
            let signature = frame_signature(flat);
            same_camera(&light_signature, &signature)
                && same_flat_filter(&light_signature, &signature, &selected.rules)
        })
        .collect();
    nearer.sort_by_key(|(gap, _, _)| *gap);

    // Readings differ from frame to frame, so frames group by what their
    // reason is about, and a group shows its nearest frame's reason.
    let mut groups: Vec<(String, FlatsNotUsed)> = Vec::new();
    for (_, at, flat) in nearer {
        let night = nights.night_of_frame(&flat.rig_uuid, &flat.frame_uuid, at);
        let full = groups.len() == FLATS_NOT_USED_LISTED;
        if full && groups.last().is_some_and(|(_, last)| last.night != night) {
            break;
        }
        let reason = flat_not_used_reason(flat, light, &light_signature, selected);
        let topic = reason
            .split([' ', '=', ':'])
            .next()
            .unwrap_or_default()
            .to_string();
        match groups
            .iter_mut()
            .find(|(seen, group)| *seen == topic && group.night == night)
        {
            Some((_, group)) => group.frames += 1,
            None if full => {}
            None => groups.push((
                topic,
                FlatsNotUsed {
                    night,
                    frames: 1,
                    reason,
                },
            )),
        }
    }
    groups.into_iter().map(|(_, group)| group).collect()
}

/// Why a stack leaves out this raw flat, which lies nearer the light than
/// the flats it uses.
fn flat_not_used_reason(
    flat: &CalibrationFrame,
    light: &FrameMeta,
    light_signature: &Signature,
    selected: &CalibrationSelection,
) -> String {
    const ACROSS_A_CHANGE: &str = "on the far side of a measured change";
    let rules = &selected.rules;
    if selected
        .flat
        .iter()
        .any(|frame| frame.frame_uuid == flat.frame_uuid)
    {
        if selected.flat_held_back.contains(&flat.frame_uuid) {
            return ACROSS_A_CHANGE.to_string();
        }
        let adopted = seiza_calibration::library::adopted_master(
            CalibrationKind::Flat,
            &selected.flat,
            &selected.flat_held_back,
            rules,
        );
        return match adopted {
            Some(_) => "an external master is used instead".to_string(),
            None => flat_cannot_join(flat, &selected.flat, rules),
        };
    }
    let refused = flat.kept_out.is_some()
        || !validity_admits(flat, light.timestamp)
        || !sensor_matches(light, flat, rules)
        || !seiza_calibration::library::matching::flat_matches(&library_light(light), flat, rules);
    if refused {
        // The readings are worded for a master; this is a raw flat.
        return refusal(light, light_signature, flat, rules)
            .replace("master=", "flat=")
            .replace("master did not", "flat did not");
    }
    if selected.flat_basis.event().is_some() {
        ACROSS_A_CHANGE.to_string()
    } else if selected.flat_family.is_some() {
        "from another measured flat family".to_string()
    } else {
        "left out by measured flat grouping".to_string()
    }
}

/// Why a matching raw flat found no other raw flat in `matched` to build a
/// master with, by the tests a master's frames must pass among themselves.
fn flat_cannot_join(
    flat: &CalibrationFrame,
    matched: &[CalibrationFrame],
    rules: &Rules,
) -> String {
    let tolerances = rules.coherence_tolerances();
    let hours = (tolerances.flat_session_seconds as f64 / 3600.0).round();
    let same_session: Vec<&CalibrationFrame> = matched
        .iter()
        .filter(|other| !other.is_master && other.frame_uuid != flat.frame_uuid)
        .filter(|other| match (flat.captured_at, other.captured_at) {
            (Some(at), Some(other)) => at.abs_diff(other) <= tolerances.flat_session_seconds,
            _ => true,
        })
        .collect();
    if same_session.is_empty() {
        return format!("no other flat within {hours} h (a master needs {MIN_MASTER_FRAMES})");
    }
    let same_temperature: Vec<&CalibrationFrame> = same_session
        .into_iter()
        .filter(|other| match (flat.camera_temp, other.camera_temp) {
            (Some(at), Some(other)) => (at - other).abs() <= tolerances.master_temperature_c,
            _ => true,
        })
        .collect();
    if same_temperature.is_empty() {
        return format!(
            "no other flat within {hours} h and {} °C",
            tolerances.master_temperature_c
        );
    }
    let same_angle = same_temperature
        .iter()
        .any(|other| match (flat.rotation, other.rotation) {
            (Some(at), Some(other)) => rotation_gap(at, other) <= tolerances.rotation_deg,
            _ => true,
        });
    if same_angle {
        "could not join the master".to_string()
    } else {
        format!(
            "no other flat within {hours} h and {}° of rotation",
            tolerances.rotation_deg
        )
    }
}

/// Whether a flat is for the light's filter: a flat for another filter is
/// another flat, not a near miss.
fn same_flat_filter(light: &Signature, frame: &Signature, rules: &Rules) -> bool {
    let filter_only = |filter: &Option<String>| {
        let mut signature = seiza_calibration::FrameSignature::default();
        signature.filter = filter.clone();
        signature
    };
    seiza_calibration::optics_consistent(
        &filter_only(&light.seiza.filter),
        &filter_only(&frame.seiza.filter),
        &rules.tolerances(),
    )
}

/// Whether a frame comes from the light's camera and sensor size; frames
/// from another rig are counted, not explained.
pub(super) fn same_camera(light: &Signature, frame: &Signature) -> bool {
    let differs = |left: Option<i64>, right: Option<i64>| matches!((left, right), (Some(a), Some(b)) if a != b);
    let other_camera = matches!(
        (light.seiza.camera.as_deref(), frame.seiza.camera.as_deref()),
        (Some(a), Some(b)) if !a.eq_ignore_ascii_case(b)
    );
    !(other_camera
        || differs(light.seiza.width, frame.seiza.width)
        || differs(light.seiza.height, frame.seiza.height))
}

/// Whether a flat is for the light's filter at all; a flat for another
/// filter is another flat, not a near miss.
pub(super) fn same_filter(light: &Signature, frame: &Signature) -> bool {
    let filter_only = |filter: &Option<String>| {
        let mut signature = seiza_calibration::FrameSignature::default();
        signature.filter = filter.clone();
        signature
    };
    seiza_calibration::optics_consistent(
        &filter_only(&light.seiza.filter),
        &filter_only(&frame.seiza.filter),
        &seiza_calibration::MatchTolerances::default(),
    )
}

// ---------- Why a light got its masters ----------

/// Where a project's nights split, for the date links of its report: the
/// split of the profile most of its lights were shot under. A project
/// keeps one profile, so each light's own night (`LightNights::night_of`)
/// and this agree; a project whose lights carry several still names each
/// light's night by its own.
fn project_night_boundary(
    rows: &[(crate::models::AcquiredImage, String, String)],
    light_nights: &LightNights,
) -> i64 {
    let mut counts: BTreeMap<Option<&str>, usize> = BTreeMap::new();
    for (image, _, _) in rows {
        *counts.entry(image.profile_id.as_deref()).or_default() += 1;
    }
    let profile = counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .and_then(|(profile, _)| profile);
    light_nights.of_profile(profile).boundary_seconds
}

/// Where this catalog's lights' nights split, as Images groups them; noon
/// UTC when its lights cannot be read. A rig's calibration frames split at
/// its own local noon instead ([`Nights`]).
pub fn catalog_night_boundary(conn: &Connection) -> i64 {
    crate::hosted::catalog_night_boundary(conn).unwrap_or(12 * 3600)
}

/// Build the calibration coverage report for one project's lights.
///
/// One representative light per night and filter is read from disk (header
/// only) and matched against the library exactly as a stack build would,
/// so the report describes what calibration WOULD apply — not just what
/// files exist. Rejected lights never reach a stack, so they are left out
/// unless `include_rejected` is set.
pub fn project_calibration_report(
    access: &dyn CatalogAccess,
    project_id: ProjectId,
    directory_tree: &crate::directory_tree::DirectoryTree,
    include_rejected: bool,
    nights_view: Option<LightNightSplit>,
) -> Result<ProjectCalibrationReport> {
    // Bucket lights by (night, filter) and pick the median exposure of each
    // bucket as its representative. Lights take the nights Images groups
    // them by, their profile's rig's local noon (a project's lights share
    // its profile); calibration frames their own rig's. The catalog is read
    // in short steps between the header reads.
    let (rows, rig_nights, light_nights, library) = access.read_step(|conn| {
        let rows = crate::db::images::query_scoped(
            &crate::db::Database::new(conn),
            None,
            Some(project_id),
            None,
            None,
            0,
        )
        .context("querying project lights")?;
        let rig_nights = Nights::load(conn);
        let light_nights = LightNights::from_nights(conn, &rig_nights, nights_view);
        // The library is read once, not once a night and filter.
        let library = LibrarySnapshot::load(conn)?;
        Ok((rows, rig_nights, light_nights, library))
    })?;
    let boundary = project_night_boundary(&rows, &light_nights);
    let frame_night = |frame: &CalibrationFrame| {
        frame
            .captured_at
            .map(|at| rig_nights.night_of_frame(&frame.rig_uuid, &frame.frame_uuid, at))
    };
    let mut buckets: HashMap<(String, String), Vec<(i64, String)>> = HashMap::new();
    let mut rejected_lights = 0usize;
    for (image, _project, _target) in &rows {
        if image.grading_status == 2 {
            rejected_lights += 1;
            if !include_rejected {
                continue;
            }
        }
        let Some(acquired) = image.acquired_date else {
            continue;
        };
        let Some(basename) = crate::utils::extract_filename(&image.metadata) else {
            continue;
        };
        buckets
            .entry((
                light_nights.night_of(image.profile_id.as_deref(), acquired),
                image.filter_name.clone(),
            ))
            .or_default()
            .push((acquired, basename));
    }

    let mut lights_missing_files = 0usize;
    let mut nights: HashMap<String, CalibrationNightReport> = HashMap::new();
    // Distinct matching frames per kind, across every representative.
    // Each matching frame's capture time and night.
    #[allow(clippy::type_complexity)]
    let mut kind_frames: HashMap<
        CalibrationKind,
        HashMap<String, (Option<i64>, Option<String>)>,
    > = HashMap::new();
    let mut nights_without_nightly_flats: Vec<String> = Vec::new();
    let mut worst_flat_age: Option<(String, String, f64)> = None;

    let mut keys: Vec<(String, String)> = buckets.keys().cloned().collect();
    keys.sort();
    let flats: Vec<CalibrationFrame> = library.of_kind(CalibrationKind::Flat).cloned().collect();
    for key in keys {
        let mut lights = buckets.remove(&key).unwrap_or_default();
        let (night, filter) = key;
        lights.sort();
        // The median light stands for the bucket; walk outward if its file
        // is missing so one lost file does not blank a night.
        let mut representative = None;
        let middle = lights.len() / 2;
        let mut order: Vec<usize> = (0..lights.len()).collect();
        order.sort_by_key(|index| index.abs_diff(middle));
        for index in order {
            let (acquired, basename) = &lights[index];
            if let Some(path) = directory_tree.find_file_first(basename) {
                representative = Some((*acquired, path.clone()));
                break;
            }
        }
        let Some((light_at, light_path)) = representative else {
            lights_missing_files += lights.len();
            continue;
        };

        let meta = crate::frame_headers::read_frame_meta(&light_path);
        let selected = library.select(&meta);

        let day_seconds = 86_400i64;
        let age_days = |captured: Option<i64>| {
            captured.map(|at| (at.abs_diff(light_at)) as f64 / day_seconds as f64)
        };
        let nearest_age = |frames: &[CalibrationFrame]| {
            frames
                .iter()
                .filter_map(|frame| age_days(frame.captured_at))
                .min_by(f64::total_cmp)
        };

        for (kind, frames) in [
            (CalibrationKind::Bias, &selected.bias),
            (CalibrationKind::Dark, &selected.dark),
            (CalibrationKind::DarkFlat, &selected.dark_flat),
            (CalibrationKind::Flat, &selected.flat),
        ] {
            let entry = kind_frames.entry(kind).or_default();
            for frame in frames {
                entry.insert(
                    frame.frame_uuid.clone(),
                    (frame.captured_at, frame_night(frame)),
                );
            }
        }

        let flat_session_at = nearest_master_flat_at(&selected, light_at);
        let nightly_flats = age_days(flat_session_at).is_some_and(|age| age <= 1.0);
        if !selected.flat.is_empty() && !nightly_flats {
            nights_without_nightly_flats.push(night.clone());
        }
        // Flats past the age the light's rules call worth a look, unless
        // they turned that check off.
        if let Some(age) = age_days(flat_session_at)
            && age > selected.rules.flat_check_age_days
            && selected.rules.mode(Check::OldFlats) != CheckMode::Off
            && worst_flat_age
                .as_ref()
                .is_none_or(|(_, _, worst)| age > *worst)
        {
            worst_flat_age = Some((night.clone(), filter.clone(), age));
        }

        // The darks one master would take, the way a stack reduces them.
        let dark_master =
            coherent_master_subset(CalibrationKind::Dark, &selected.dark, &selected.rules);
        let dark_master_nights = dark_master
            .iter()
            .filter_map(frame_night)
            .collect::<std::collections::HashSet<_>>()
            .len();
        let external_masters =
            access.read_step(|conn| external_master_notes(conn, &meta, &selected))?;
        let flat_near_miss = if selected.flat.is_empty() {
            flat_near_miss_in(&flats, &meta, &rig_nights, &selected.rules)
        } else {
            None
        };
        let flats_not_used = if nightly_flats {
            Vec::new()
        } else {
            nearer_flats_not_used(
                &flats,
                &meta,
                light_at,
                &selected,
                flat_session_at,
                &rig_nights,
            )
        };
        let cannot_calibrate =
            calibration_gaps(&meta, &selected, &rig_nights, || Ok(flats.as_slice()))?
                .into_iter()
                .find(|gap| gap.mode == CheckMode::Flag)
                .map(|gap| gap.reason);

        let mut missing = Vec::new();
        if selected.bias.is_empty() {
            missing.push("bias".to_string());
        }
        if selected.dark.is_empty() {
            missing.push("dark".to_string());
        }
        if selected.flat.is_empty() {
            missing.push("flat".to_string());
        }

        let filter_report = CalibrationNightFilter {
            filter,
            lights: lights.len(),
            bias_frames: selected.bias.len(),
            dark_frames: selected.dark.len(),
            dark_age_days: nearest_age(&selected.dark),
            dark_master_frames: dark_master.len(),
            dark_master_nights,
            dark_flat_frames: selected.dark_flat.len(),
            flat_frames: selected.flat.len(),
            flat_session: flat_session_at.and_then(|at| {
                let frame = selected
                    .flat
                    .iter()
                    .find(|frame| frame.captured_at == Some(at))
                    .or(selected.flat.first())?;
                Some(rig_nights.night_of_frame(&frame.rig_uuid, &frame.frame_uuid, at))
            }),
            flat_age_days: age_days(flat_session_at),
            nightly_flats,
            missing,
            flat_near_miss,
            flats_not_used,
            external_masters,
            cannot_calibrate,
        };
        let entry = nights
            .entry(night.clone())
            .or_insert(CalibrationNightReport {
                night,
                lights: 0,
                filters: Vec::new(),
            });
        entry.lights += filter_report.lights;
        entry.filters.push(filter_report);
    }

    let mut nights: Vec<CalibrationNightReport> = nights.into_values().collect();
    nights.sort_by(|left, right| right.night.cmp(&left.night));

    let mut kinds = Vec::new();
    for kind in [
        CalibrationKind::Bias,
        CalibrationKind::Dark,
        CalibrationKind::DarkFlat,
        CalibrationKind::Flat,
    ] {
        let frames = kind_frames.remove(&kind).unwrap_or_default();
        let mut sessions: Vec<String> = frames
            .values()
            .filter_map(|(_, night)| night.clone())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        sessions.sort_by(|left, right| right.cmp(left));
        kinds.push(CalibrationKindSummary {
            kind: kind.as_str().to_string(),
            matching_frames: frames.len(),
            newest_at: frames.values().filter_map(|(at, _)| *at).max(),
            oldest_at: frames.values().filter_map(|(at, _)| *at).min(),
            sessions,
        });
    }

    let mut warnings = Vec::new();
    // With no lights to match, every kind would read as missing.
    for summary in kinds.iter().filter(|_| !nights.is_empty()) {
        if summary.matching_frames == 0 && summary.kind != "dark_flat" {
            warnings.push(format!(
                "No {} frames match any of this project's lights",
                summary.kind
            ));
        }
    }
    if !nights_without_nightly_flats.is_empty() {
        nights_without_nightly_flats.sort();
        nights_without_nightly_flats.dedup();
        warnings.push(format!(
            "{} of {} nights have no same-night flats",
            nights_without_nightly_flats.len(),
            nights.len()
        ));
    }
    if let Some((night, filter, age)) = worst_flat_age {
        warnings.push(format!(
            "The {filter} flats nearest the {night} lights are {age:.0} days away — dust moves; consider fresh flats"
        ));
    }

    Ok(ProjectCalibrationReport {
        nights,
        kinds,
        warnings,
        lights_missing_files,
        rejected_lights,
        rejected_included: include_rejected,
        night_boundary_seconds: boundary,
    })
}

#[cfg(test)]
mod tests;
