//! Why a light got its masters: each frame that did or did not calibrate
//! it, with the rule that decided.

use super::catalog::query_kind;
use super::matching::{coherent_master_subset, light_signature, sensor_matches, LibrarySnapshot};
use super::report::{refusal, same_camera, same_filter, FlatNearMiss};
use super::rigs::rig_label;
use super::{
    flat_groups, night_of, quality, rules, CalibrationFrame, CalibrationKind, ExternalMasterPolicy,
    HealthLibrary, LightFinding, Nights, RuleNote, Rules,
};
use crate::frame_headers::FrameMeta;
use anyhow::Result;
use rusqlite::Connection;
use seiza_calibration::library::matching::{frame_signature, rotation_gap, validity_admits};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// For one light, every frame the library holds for its camera and what
/// became of it: the frames each master would take, the frames that match
/// but lose to a nearer set, and the frames refused, with the reason, all
/// grouped by night.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "ImageCalibrationExplanation"))]
pub struct CalibrationExplanation {
    pub light: ExplainedLight,
    pub kinds: Vec<KindExplanation>,
    /// What the library's health check finds for this light now, poor
    /// first, each naming the kinds it is about.
    pub findings: Vec<LightFinding>,
    /// What a check would have found had a setting not turned it off, so
    /// the account can say why the light was not flagged.
    pub waived: Vec<LightFinding>,
    /// The rules the light was matched and checked with.
    pub rules: ExplainedRules,
}

/// The rules one light was matched and checked with: its rig, and every
/// setting that differs from its default, with who set it.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "LightCalibrationRules"))]
pub struct ExplainedRules {
    /// The library's key for the light's rig, from its telescope, camera,
    /// frame size and binning; the key a rig's own settings are kept under.
    pub rig_uuid: String,
    /// How the light's header names the rig.
    pub rig_name: String,
    /// Whether the rig has settings of its own.
    pub rig_has_settings: bool,
    #[cfg_attr(
        feature = "ts",
        ts(type = "Array<import('../../api/types/images').CalibrationRuleNote>")
    )]
    pub notes: Vec<RuleNote>,
}

/// The readings matching compares, as the light's header gives them.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationExplainedLight"))]
pub struct ExplainedLight {
    pub file: String,
    pub night: Option<String>,
    pub filter: Option<String>,
    pub exposure_s: Option<f64>,
    pub gain: Option<i64>,
    pub offset: Option<i64>,
    pub binning: Option<String>,
    pub camera_temp: Option<f64>,
    pub rotator_deg: Option<f64>,
    pub camera: Option<String>,
    pub telescope: Option<String>,
    pub focal_length_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationKindExplanation"))]
pub struct KindExplanation {
    /// `bias`, `dark` or `flat`.
    #[cfg_attr(
        feature = "ts",
        ts(type = "import('../../api/types/common').CalibrationKind")
    )]
    pub kind: String,
    /// The frames a master would take, in sum: how many, their sensor
    /// temperatures and their nights, to set against the light's.
    pub master: FrameSpan,
    /// The nights whose frames a master would take.
    pub used: Vec<NightFrames>,
    /// Frames that match, but another set was taken instead.
    pub matching_unused: Vec<NightFrames>,
    /// Frames that do not match, by night and reason, newest night first.
    pub refused: Vec<RefusedFrames>,
    /// Frames that match but stay out, each with its file and why: graded
    /// poor or kept out by hand. They are counted under `refused` too.
    pub kept_out: Vec<KeptOutFrame>,
    /// Frames the master would take though they are graded suspect, each
    /// with its file and the grade's reason.
    pub suspect: Vec<SuspectFrame>,
    /// Flats for other filters, counted rather than listed.
    pub other_filters: usize,
    /// Frames from another camera or sensor size, counted.
    pub other_cameras: usize,
    /// Flats only: how they were chosen around a measured change, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub chosen_by: Option<String>,
    /// Flats only: the choice itself, for the panel to mark.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "ts",
        ts(optional, type = "import('../../api/types/images').FlatBasis")
    )]
    pub basis: Option<flat_groups::FlatBasis>,
    /// Flats only: the response family they come from, when measured
    /// grouping chose one at another angle than the light's or by its own
    /// pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "ts",
        ts(optional, type = "import('../../api/types/images').FlatFamilyNote")
    )]
    pub family: Option<flat_groups::FlatFamily>,
    /// Flats only: when the master mixes nights measured alike, the largest
    /// difference between them, fractions of the background.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub alike: Option<MeasuredAlike>,
    /// Flats only: a person's choices for this light, in force or orphaned.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(
        feature = "ts",
        ts(
            optional,
            type = "Array<import('../../api/types/images').FlatChoiceNote>"
        )
    )]
    pub choices: Vec<flat_groups::ChoiceNote>,
    /// Flats only, with measured grouping: the changes a person could put
    /// this light on a side of, and the groups it could take.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub choice_options: Option<flat_groups::ChoiceOptions>,
}

/// Nights of one master whose flats were measured against each other and
/// found alike.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationMeasuredAlike"))]
pub struct MeasuredAlike {
    pub nights: usize,
    pub dust: f64,
    pub broad: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationNightFrames"))]
pub struct NightFrames {
    pub night: String,
    pub frames: usize,
    /// The coldest and warmest sensor reading among them.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub temp_min_c: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub temp_max_c: Option<f64>,
}

/// What a set of calibration frames spans: how many, the sensor
/// temperatures they were shot at, and the nights. Two frames from one warm
/// night read very differently here from eighty at the set point.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationFrameSpan"))]
pub struct FrameSpan {
    pub frames: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub temp_min_c: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub temp_max_c: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub first_night: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub last_night: Option<String>,
    pub nights: usize,
}

impl FrameSpan {
    /// Sum up frames given as (sensor temperature, night).
    pub fn of(frames: impl IntoIterator<Item = (Option<f64>, Option<String>)>) -> Self {
        let mut span = Self::default();
        let mut nights = BTreeSet::new();
        for (temp, night) in frames {
            span.frames += 1;
            if let Some(temp) = temp.filter(|temp| temp.is_finite()) {
                span.temp_min_c = Some(span.temp_min_c.map_or(temp, |min| min.min(temp)));
                span.temp_max_c = Some(span.temp_max_c.map_or(temp, |max| max.max(temp)));
            }
            nights.extend(night);
        }
        span.nights = nights.len();
        span.first_night = nights.first().cloned();
        span.last_night = nights.last().cloned();
        span
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationKeptOutFrame"))]
pub struct KeptOutFrame {
    pub file: String,
    pub night: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationSuspectFrame"))]
pub struct SuspectFrame {
    pub file: String,
    pub night: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CalibrationRefusedFrames"))]
pub struct RefusedFrames {
    pub night: String,
    pub frames: usize,
    pub reason: String,
}

/// The changes a light's Calibration panel offers it a side of: those it
/// was shot during, those its flats were chosen around, and those it has a
/// side of already (see [`LibrarySnapshot::flat_choice_options`]).
pub fn offered_flat_changes(conn: &Connection, light: &FrameMeta) -> Result<HashSet<String>> {
    let snapshot = LibrarySnapshot::load(conn)?;
    let selected = snapshot.select(light);
    Ok(snapshot
        .flat_choice_options(light, &selected)
        .map(|options| {
            options
                .changes
                .into_iter()
                .map(|change| change.key)
                .collect()
        })
        .unwrap_or_default())
}

pub fn explain_calibration(conn: &Connection, light: &FrameMeta) -> Result<CalibrationExplanation> {
    let nights = Nights::load(conn);
    let night = |frame: &CalibrationFrame| {
        frame.captured_at.map_or_else(
            || "unknown".to_string(),
            |at| nights.night_of_frame(&frame.rig_uuid, &frame.frame_uuid, at),
        )
    };
    let snapshot = LibrarySnapshot::load(conn)?;
    let selected = snapshot.select(light);
    let light_signature = light_signature(light);
    let suspect_reasons = quality::suspect_reasons(conn)?;
    let file_of = |frame: &CalibrationFrame| {
        frame
            .source_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let by_night = |frames: &[CalibrationFrame]| {
        let mut nights: BTreeMap<String, Vec<Option<f64>>> = BTreeMap::new();
        for frame in frames {
            nights
                .entry(night(frame))
                .or_default()
                .push(frame.camera_temp);
        }
        nights
            .into_iter()
            .rev()
            .map(|(night, temps)| {
                let span = FrameSpan::of(temps.into_iter().map(|temp| (temp, None)));
                NightFrames {
                    night,
                    frames: span.frames,
                    temp_min_c: span.temp_min_c,
                    temp_max_c: span.temp_max_c,
                }
            })
            .collect::<Vec<_>>()
    };
    let mut kinds = Vec::new();
    for (kind, chosen) in [
        (CalibrationKind::Bias, &selected.bias),
        (CalibrationKind::Dark, &selected.dark),
        (CalibrationKind::DarkFlat, &selected.dark_flat),
        (CalibrationKind::Flat, &selected.flat),
    ] {
        let master = coherent_master_subset(kind, chosen, &selected.rules);
        let in_master: HashSet<&str> = master
            .iter()
            .map(|frame| frame.frame_uuid.as_str())
            .collect();
        let unused: Vec<CalibrationFrame> = chosen
            .iter()
            .filter(|frame| !in_master.contains(frame.frame_uuid.as_str()))
            .cloned()
            .collect();
        let chosen_uuids: HashSet<&str> = chosen
            .iter()
            .map(|frame| frame.frame_uuid.as_str())
            .collect();
        let (mut other_filters, mut other_cameras) = (0, 0);
        let mut refused: BTreeMap<(String, String), usize> = BTreeMap::new();
        for candidate in query_kind(conn, kind)? {
            if chosen_uuids.contains(candidate.frame_uuid.as_str()) {
                continue;
            }
            let signature = frame_signature(&candidate);
            if !same_camera(&light_signature, &signature) {
                other_cameras += 1;
                continue;
            }
            if kind == CalibrationKind::Flat && !same_filter(&light_signature, &signature) {
                other_filters += 1;
                continue;
            }
            let reason = refusal(light, &light_signature, &candidate, &selected.rules);
            *refused.entry((night(&candidate), reason)).or_default() += 1;
        }
        let mut refused: Vec<RefusedFrames> = refused
            .into_iter()
            .map(|((night, reason), frames)| RefusedFrames {
                night,
                frames,
                reason,
            })
            .collect();
        refused.sort_by(|left, right| {
            right
                .night
                .cmp(&left.night)
                .then(left.reason.cmp(&right.reason))
        });
        let kept_out = selected
            .kept_out
            .iter()
            .filter(|frame| frame.kind == kind)
            .map(|frame| KeptOutFrame {
                file: file_of(frame),
                night: night(frame),
                reason: frame.kept_out.clone().unwrap_or_default(),
            })
            .collect();
        let suspect = master
            .iter()
            .filter_map(|frame| {
                let reason = suspect_reasons.get(&frame.frame_uuid)?;
                Some(SuspectFrame {
                    file: file_of(frame),
                    night: night(frame),
                    reason: if reason.is_empty() {
                        "Graded suspect".to_string()
                    } else {
                        reason.clone()
                    },
                })
            })
            .collect();
        let (chosen_by, basis, alike) = if kind == CalibrationKind::Flat {
            let basis = (selected.flat_basis != flat_groups::FlatBasis::Nearest)
                .then(|| selected.flat_basis.clone());
            // The family first: which light path, then which side of a
            // change.
            let chosen_by = [
                selected
                    .flat_family
                    .as_ref()
                    .and_then(flat_groups::describe_family),
                flat_groups::describe_basis(&selected.flat_basis, &selected.rules),
            ]
            .into_iter()
            .flatten()
            .reduce(|family, basis| format!("{family}. {basis}"));
            (
                chosen_by,
                basis,
                // Grouping by time says nothing of measurements.
                (selected.rules.flat_grouping == rules::FlatGrouping::Measured)
                    .then(|| measured_alike(conn, &master))
                    .flatten(),
            )
        } else {
            (None, None, None)
        };
        kinds.push(KindExplanation {
            chosen_by,
            basis,
            alike,
            family: (kind == CalibrationKind::Flat)
                .then(|| {
                    selected
                        .flat_family
                        .clone()
                        .filter(|family| flat_groups::describe_family(family).is_some())
                })
                .flatten(),
            choices: if kind == CalibrationKind::Flat {
                selected.flat_choices.clone()
            } else {
                Vec::new()
            },
            choice_options: (kind == CalibrationKind::Flat)
                .then(|| snapshot.flat_choice_options(light, &selected))
                .flatten(),
            kind: kind.as_str().to_string(),
            master: FrameSpan::of(
                master
                    .iter()
                    .map(|frame| (frame.camera_temp, frame.captured_at.map(|_| night(frame)))),
            ),
            used: by_night(&master),
            matching_unused: by_night(&unused),
            refused,
            kept_out,
            suspect,
            other_filters,
            other_cameras,
        });
    }
    let health = HealthLibrary::load(conn)?;
    let (mut findings, waived) = if health.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        let judged = health.judge(light, &selected.rules)?;
        (judged.findings, judged.waived)
    };
    findings.sort_by_key(|finding| std::cmp::Reverse(finding.level));
    let rules = ExplainedRules {
        rig_uuid: rules::light_rig_uuid(light),
        rig_name: rig_label(light),
        rig_has_settings: selected.rules.rig.is_some(),
        notes: selected.rules.notes(),
    };
    Ok(CalibrationExplanation {
        light: ExplainedLight {
            file: light
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            night: light.timestamp.map(|at| night_of(at, nights.catalog())),
            filter: light.filter.clone(),
            exposure_s: light.exposure_s,
            gain: light.gain,
            offset: light.offset,
            binning: light
                .binning_x
                .zip(light.binning_y)
                .map(|(x, y)| format!("{x}x{y}")),
            camera_temp: light.camera_temp,
            rotator_deg: light.rotator_position,
            camera: light.camera.clone(),
            telescope: light.telescope.clone(),
            focal_length_mm: light.focal_length_mm,
        },
        kinds,
        findings,
        waived,
        rules,
    })
}

/// When a flat master's frames span nights that were measured against each
/// other and found alike: how many nights and the largest differences.
fn measured_alike(conn: &Connection, flats: &[CalibrationFrame]) -> Option<MeasuredAlike> {
    let book = flat_groups::load_book(conn).ok()?;
    let sessions: BTreeSet<usize> = flats
        .iter()
        .map(|frame| book.session_of_frame(&frame.frame_uuid))
        .collect::<Option<_>>()?;
    let sessions: Vec<usize> = sessions.into_iter().collect();
    if sessions.len() < 2 || !book.measured_alike(&sessions) {
        return None;
    }
    let (mut dust, mut broad) = (0f64, 0f64);
    for (i, a) in sessions.iter().enumerate() {
        for b in &sessions[i + 1..] {
            if let Some(c) = book.comparison(*a, *b) {
                dust = dust.max(c.dust);
                broad = broad.max(c.broad);
            }
        }
    }
    Some(MeasuredAlike {
        nights: sessions.len(),
        dust,
        broad,
    })
}

/// The flats a light would take if its rotator angle did not count: the
/// nearest angle among `flats`, the library's flats, and every flat from
/// that session at it. None when the light records no angle, or no flat is
/// refused for angle alone.
pub(super) fn flat_near_miss_in(
    flats: &[CalibrationFrame],
    light: &FrameMeta,
    nights: &Nights,
    rules: &Rules,
) -> Option<FlatNearMiss> {
    let light_rotation = light.rotator_position.filter(|angle| angle.is_finite())?;
    let tolerance = rules.tolerances();
    let mut relaxed = rules.tolerances();
    relaxed.rotation_deg = 180.0;
    let light_signature = light_signature(light);
    let policy = rules.external_masters;
    let mut near: Vec<(f64, CalibrationFrame)> = Vec::new();
    for candidate in flats {
        if (candidate.is_master && policy == ExternalMasterPolicy::Ignore)
            || candidate.kept_out.is_some()
            || !validity_admits(candidate, light.timestamp)
            || !sensor_matches(light, candidate, rules)
        {
            continue;
        }
        let Some(rotation) = candidate.rotation.filter(|angle| angle.is_finite()) else {
            continue;
        };
        let signature = frame_signature(candidate);
        let optics = if candidate.is_master {
            seiza_calibration::optics_consistent(&light_signature.seiza, &signature.seiza, &relaxed)
        } else {
            seiza_calibration::optics_match(&light_signature.seiza, &signature.seiza, &relaxed)
        };
        let off = rotation_gap(light_rotation, rotation);
        if optics && off > tolerance.rotation_deg {
            near.push((off, candidate.clone()));
        }
    }
    // Nearest angle first, then nearest in time.
    let distance = |frame: &CalibrationFrame| match (frame.captured_at, light.timestamp) {
        (Some(at), Some(light)) => at.abs_diff(light),
        _ => u64::MAX,
    };
    near.sort_by(|(left_off, left), (right_off, right)| {
        left_off
            .total_cmp(right_off)
            .then(distance(left).cmp(&distance(right)))
    });
    let (off, best) = near.first()?;
    let best_rotation = best.rotation.unwrap_or(light_rotation);
    let night = |frame: &CalibrationFrame| {
        frame
            .captured_at
            .map(|at| nights.night_of_frame(&frame.rig_uuid, &frame.frame_uuid, at))
    };
    let session = night(best);
    let frames = near
        .iter()
        .filter(|(_, frame)| {
            night(frame) == session
                && frame.rotation.is_some_and(|angle| {
                    rotation_gap(angle, best_rotation) <= tolerance.rotation_deg
                })
        })
        .count();
    Some(FlatNearMiss {
        filter: best.filter.clone(),
        flat_rotation_deg: best_rotation,
        light_rotation_deg: light_rotation,
        off_by_deg: *off,
        tolerance_deg: tolerance.rotation_deg,
        session,
        frames,
    })
}

#[cfg(test)]
mod tests;
