//! Calibration frames delivered with an export: the flat and dark sets,
//! where each file goes, and finding source files that moved.

use super::matching::{calibration_gaps, coherent_master_subset, light_signature, LightMatcher};
use super::{
    flat_groups, kind_from_meta, rules, CalibrationFrame, CalibrationKind, CalibrationSelection,
    Check, CheckMode, Nights, Rules, MAX_MASTER_FRAMES,
};
use crate::frame_headers::FrameMeta;
use anyhow::Result;
use rusqlite::Connection;
use seiza_calibration::library::matching::{
    exposure_matches, frame_signature, signature_sensor_matches, temperature_matches,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The calibration frames an export places beside one light, and the flat
/// session they came from.
pub struct ExportCalibration {
    pub items: Vec<(CalibrationKind, CalibrationFrame, PathBuf)>,
    /// The night the light's flats were shot, as one path component, when it
    /// has flats. The light and its flats share this component so a stacker
    /// grouping on it pairs each night's lights with that night's flats.
    pub flat_session: Option<String>,
    /// Frames that matched this light but stay out: graded poor, kept out
    /// by hand, or marked for stray light.
    pub kept_out: Vec<PathBuf>,
    /// The darks this light's master is built from, so an export can keep
    /// two lights' different sets from being integrated as one.
    pub dark_set: Option<DarkSet>,
    /// Why the light cannot be calibrated properly, as a stack would judge
    /// it ([`calibration_gap`]): only a gap whose check flags it. Matched
    /// flats none of whose files is on disk count as no flat
    /// ([`FLAT_FILES_NOT_FOUND`]). An export that leaves out what stacks
    /// leave out skips the light. Judged only when asked.
    pub gap: Option<String>,
    /// Why the light goes out with no flats, when the library holds flats
    /// for its sensor or matched some whose files are gone: the reason
    /// [`calibration_gap`] gives for no matching flat, or
    /// [`FLAT_FILES_NOT_FOUND`]. Set whatever the flat check's setting, so an
    /// export that keeps the light can still say so.
    pub without_flats: Option<String>,
    /// Calibration frames the library matched to this light but whose file
    /// is missing, unreadable or not the frame its row describes, by the
    /// path the catalog records. They stay out of the export.
    pub missing: Vec<PathBuf>,
    /// The rules the light was matched with: its rig's, the server's or the
    /// defaults.
    pub rules: Arc<Rules>,
    /// The flats this light's master takes, so an export can give lights
    /// that need different flats different sessions.
    pub flat_set: Option<FlatSet>,
    /// How the light's flats were chosen around a measured change, when one
    /// touches it (see [`flat_groups`]).
    pub flat_choice: Option<FlatChoice>,
}

/// One light's flat master, as an export names it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FlatSet {
    /// The night of its earliest flat: the session label it starts from.
    pub night: String,
    /// Which flats, sorted.
    pub frame_uuids: Vec<String>,
    /// The key of the change map a stack carries these flats across with,
    /// when it does.
    pub correction: Option<String>,
}

/// How a light's flats were chosen around a measured change, in words.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatChoice {
    /// `same_side`, `other_angle`, `corrected`, `no_same_side` or
    /// `undetermined`.
    pub basis: &'static str,
    /// The light's account of it.
    pub text: String,
    /// Whether the light is worth a look for it.
    pub flagged: bool,
    /// The change, with its window.
    pub change: String,
}

/// The same coherent inputs for exports and collaboration delivery. The
/// caller applies gap checks before remapping missing paths, as exports do.
pub fn delivery_selection(mut selected: CalibrationSelection) -> CalibrationSelection {
    let rules = &selected.rules;
    selected.bias = coherent_master_subset(CalibrationKind::Bias, &selected.bias, rules);
    selected.dark = coherent_master_subset(CalibrationKind::Dark, &selected.dark, rules);
    selected.dark_flat =
        coherent_master_subset(CalibrationKind::DarkFlat, &selected.dark_flat, rules);
    // A stack uses an external flat master as it is, so a delivery carries
    // that master, not raw flats that may lie far from the light.
    selected.flat = match seiza_calibration::library::adopted_master(
        CalibrationKind::Flat,
        &selected.flat,
        &selected.flat_held_back,
        rules,
    ) {
        Some(master) => vec![master.clone()],
        None => coherent_master_subset(CalibrationKind::Flat, &selected.flat, rules),
    };
    selected
}

/// One light's dark master, as an export names it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DarkSet {
    /// The folder the darks land in below `darks/`: exposure and gain.
    pub group: String,
    /// The night of the dark nearest the light.
    pub night: String,
    /// Which darks, sorted, so two lights with the same set compare equal.
    pub frame_uuids: Vec<String>,
}

/// Lights are matched one at a time, so the caller reads the catalog's
/// [`Nights`] once.
/// `judge_gap` asks for [`ExportCalibration::gap`]; an export that keeps
/// such lights passes `false`. An export of many lights matches them with
/// one [`LightMatcher`] through [`export_destinations_with`].
pub fn export_destinations(
    conn: &Connection,
    light: &FrameMeta,
    target_name: &str,
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    layout: crate::hosted::ExportLayout,
    nights: &Nights,
    judge_gap: bool,
) -> Result<ExportCalibration> {
    export_destinations_with(
        &mut LightMatcher::load(conn, false)?,
        light,
        target_name,
        directory_tree,
        layout,
        nights,
        judge_gap,
    )
}

/// Why a light has no flats when the library matched flats for it but none
/// of their files could be found or read.
pub const FLAT_FILES_NOT_FOUND: &str = "Flat files not found";

/// [`export_destinations`] with the library read once for many lights.
pub fn export_destinations_with(
    matcher: &mut LightMatcher,
    light: &FrameMeta,
    target_name: &str,
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    layout: crate::hosted::ExportLayout,
    nights: &Nights,
    judge_gap: bool,
) -> Result<ExportCalibration> {
    use crate::hosted::{session_component, ExportLayout};
    let mut selected = matcher.snapshot.select(light);
    // Judged as a stack judges it, before missing files are followed.
    let gaps = calibration_gaps(light, &selected, nights, || Ok(matcher.flats.as_slice()))?;
    let matched_flats = selected.flat.len();
    let missing = matcher.verify(&mut selected, directory_tree);
    // Flats whose files are all gone leave the light with no flats, as no
    // match does, so they count as the same gap.
    let flat_files_not_found = matched_flats > 0 && selected.flat.is_empty();
    let gap = if !judge_gap {
        None
    } else if flat_files_not_found && selected.rules.mode(Check::NoFlat) == CheckMode::Flag {
        Some(FLAT_FILES_NOT_FOUND.to_string())
    } else {
        gaps.iter()
            .find(|gap| gap.mode == CheckMode::Flag)
            .map(|gap| gap.reason.clone())
    };
    let without_flats = if flat_files_not_found {
        Some(FLAT_FILES_NOT_FOUND.to_string())
    } else if selected.flat.is_empty() {
        gaps.into_iter()
            .find(|gap| gap.check == Check::NoFlat)
            .map(|gap| gap.reason)
    } else {
        None
    };
    // Only the frames a master would build from: the coherent set nearest
    // the light per kind, the same reduction a stack makes. Everything the
    // library matched would pool every session's flats into one folder, and
    // a stacker then integrates one master flat for lights that need
    // different ones.
    let kept_out = selected
        .kept_out
        .iter()
        .map(|frame| frame.source_path.clone())
        .collect();
    let selected = delivery_selection(selected);
    let flat_session = flat_session_label(&selected.flat, nights);
    let flat_set = flat_session.clone().map(|night| {
        let mut frame_uuids: Vec<String> = selected
            .flat
            .iter()
            .map(|frame| frame.frame_uuid.clone())
            .collect();
        frame_uuids.sort();
        FlatSet {
            night,
            frame_uuids,
            correction: selected
                .flat_basis
                .correction()
                .map(|correction| correction.key.clone()),
        }
    });
    let flat_choice = selected.flat_basis.event().map(|event| FlatChoice {
        basis: selected.flat_basis.name(),
        text: flat_groups::describe_flag(&selected.flat_basis, &selected.rules)
            .or_else(|| flat_groups::describe_basis(&selected.flat_basis, &selected.rules))
            .unwrap_or_default(),
        flagged: selected.flat_basis.flags(),
        change: flat_groups::describe_change(event, &selected.rules),
    });
    let dark_set = selected.dark.first().map(|nearest| {
        let mut frame_uuids: Vec<String> = selected
            .dark
            .iter()
            .map(|frame| frame.frame_uuid.clone())
            .collect();
        frame_uuids.sort();
        DarkSet {
            group: dark_group(nearest),
            night: nearest
                .captured_at
                .map(|at| nights.night_of_frame(&nearest.rig_uuid, &nearest.frame_uuid, at))
                .unwrap_or_else(|| "undated".into()),
            frame_uuids,
        }
    });
    let target = crate::hosted::sanitize_component(target_name);
    let filter = crate::hosted::sanitize_component(light.filter.as_deref().unwrap_or("NONE"));
    let mut output = Vec::new();
    for frame in selected.bias {
        let name = frame
            .source_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let destination = match layout {
            ExportLayout::Standard => PathBuf::from("BIAS").join(&name),
            // Grouped by gain so WBPP does not integrate two sensors'
            // settings into one master bias.
            ExportLayout::Wbpp => PathBuf::from("bias")
                .join(gain_group(frame.gain))
                .join(&name),
        };
        output.push((CalibrationKind::Bias, frame, destination));
    }
    for frame in selected.dark {
        let name = frame
            .source_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let group = dark_group(&frame);
        let destination = match layout {
            ExportLayout::Standard => PathBuf::from("DARK").join(&group).join(&name),
            ExportLayout::Wbpp => PathBuf::from("darks").join(&group).join(&name),
        };
        output.push((CalibrationKind::Dark, frame, destination));
    }
    for frame in selected.dark_flat {
        let name = frame
            .source_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let group = format!(
            "{}s_G{}",
            format_number(frame.exposure_s),
            frame
                .gain
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".into())
        );
        let destination = match layout {
            ExportLayout::Standard => PathBuf::from("DARKFLAT").join(&group).join(&name),
            // WBPP has no dark-flat type: a dark flat is a dark that happens
            // to match the flats' exposure, and WBPP pairs them by exposure.
            // Keeping a separate folder would mean adding it to WBPP a second
            // time, as darks.
            ExportLayout::Wbpp => PathBuf::from("darks").join(&group).join(&name),
        };
        output.push((CalibrationKind::DarkFlat, frame, destination));
    }
    for frame in selected.flat {
        let name = frame
            .source_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        // Kept under the target, because PSF Guard matched these flats to
        // that target's lights, and under the session, because two nights of
        // one target can need different flats for one filter. Merging either
        // would have WBPP integrate both into a single master.
        let session = flat_session
            .as_deref()
            .map(session_component)
            .unwrap_or_default();
        let destination = match layout {
            ExportLayout::Standard => PathBuf::from(&target)
                .join("FLAT")
                .join(&filter)
                .join(&session)
                .join(&name),
            ExportLayout::Wbpp => PathBuf::from("flats")
                .join(&target)
                .join(&filter)
                .join(&session)
                .join(&name),
        };
        output.push((CalibrationKind::Flat, frame, destination));
    }
    output.sort_by(|left, right| left.2.cmp(&right.2));
    Ok(ExportCalibration {
        items: output,
        flat_session,
        kept_out,
        dark_set,
        gap,
        without_flats,
        missing,
        rules: Arc::clone(&selected.rules),
        flat_set,
        flat_choice,
    })
}

/// The folder a dark lands in below `darks/`: its exposure and gain, the
/// settings a stacker pairs a dark to a light by.
fn dark_group(frame: &CalibrationFrame) -> String {
    format!(
        "{}s_G{}",
        format_number(frame.exposure_s),
        frame
            .gain
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".into())
    )
}

/// The night a flat set was shot, as one path component: the observing
/// night of its earliest frame, or "undated" for frames without a capture
/// time. `None` when there are no flats.
pub fn flat_session_label(flats: &[CalibrationFrame], nights: &Nights) -> Option<String> {
    if flats.is_empty() {
        return None;
    }
    Some(
        flats
            .iter()
            .filter_map(|frame| Some((frame.captured_at?, frame)))
            .min_by_key(|(at, _)| *at)
            .map(|(at, frame)| nights.night_of_frame(&frame.rig_uuid, &frame.frame_uuid, at))
            .unwrap_or_else(|| "undated".into()),
    )
}

/// The folder a bias frame's gain puts it in. An unrecorded gain gets its own
/// group rather than joining a numbered one.
fn gain_group(gain: Option<i64>) -> String {
    match gain {
        Some(gain) => format!("G{gain}"),
        None => "G-unknown".to_string(),
    }
}

pub fn remap_missing_sources(
    selection: &mut CalibrationSelection,
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
) -> usize {
    remap_missing_sources_with(selection, directory_tree, &mut calibration_file_matches).len()
}

/// [`remap_missing_sources`], asking `matches` whether a file is a frame:
/// the recorded paths of the frames it dropped.
pub(super) fn remap_missing_sources_with(
    selection: &mut CalibrationSelection,
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    matches: &mut dyn FnMut(&CalibrationFrame, &Path) -> bool,
) -> Vec<PathBuf> {
    let mut missing = verify_sources(&mut selection.bias, directory_tree, matches);
    missing.extend(verify_sources(&mut selection.dark, directory_tree, matches));
    missing.extend(verify_sources(
        &mut selection.dark_flat,
        directory_tree,
        matches,
    ));
    missing.extend(verify_sources(&mut selection.flat, directory_tree, matches));
    missing
}

/// Check each selected frame's file, following a file that moved, and keep
/// the frames whose file is there — one frame per file. Returns the recorded
/// paths of the frames dropped because no file matched.
///
/// A file that moved (the nightly filer takes calibration frames out of the
/// drop zone) can be in the catalog twice: the row from before the move,
/// whose path is now empty, and the row from after. Both are the same frame,
/// and the first one's lookup by name lands on the second one's file. Sent
/// on together they would make Seiza refuse the whole master as a duplicate
/// input, so a file is kept once: the row recorded at that path wins over a
/// row that only found it by name, and the order the caller sorted the frames
/// in is preserved for what remains.
fn verify_sources(
    frames: &mut Vec<CalibrationFrame>,
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    matches: &mut dyn FnMut(&CalibrationFrame, &Path) -> bool,
) -> Vec<PathBuf> {
    let mut missing = Vec::new();
    // (index in the caller's order, resolved frame, found at its own path)
    let mut resolved: Vec<(usize, CalibrationFrame, bool)> = Vec::new();
    for (index, mut frame) in std::mem::take(frames).into_iter().enumerate() {
        if matches(&frame, &frame.source_path) {
            frame.source_verified = true;
            resolved.push((index, frame, true));
            continue;
        }
        let Some(filename) = frame.source_path.file_name().and_then(|name| name.to_str()) else {
            missing.push(frame.source_path.clone());
            continue;
        };
        let Some(tree) = directory_tree else {
            missing.push(frame.source_path.clone());
            continue;
        };
        let Some(paths) = tree.find_file(filename) else {
            missing.push(frame.source_path.clone());
            continue;
        };
        if let Some(path) = paths.iter().find(|path| matches(&frame, path)) {
            frame.source_path = path.clone();
            frame.source_verified = true;
            resolved.push((index, frame, false));
        } else {
            missing.push(frame.source_path.clone());
        }
    }

    // One frame per file. A row found at its own path beats one that reached
    // the file by name; between two of a kind, the earlier in the caller's
    // order wins.
    let mut winner_by_path: HashMap<PathBuf, usize> = HashMap::new();
    for (slot, (_, frame, in_place)) in resolved.iter().enumerate() {
        match winner_by_path.get(&frame.source_path) {
            None => {
                winner_by_path.insert(frame.source_path.clone(), slot);
            }
            Some(&current) if !resolved[current].2 && *in_place => {
                winner_by_path.insert(frame.source_path.clone(), slot);
            }
            Some(_) => {}
        }
    }
    let mut kept: Vec<(usize, CalibrationFrame)> = Vec::new();
    for (slot, (index, frame, _)) in resolved.into_iter().enumerate() {
        if winner_by_path.get(&frame.source_path) == Some(&slot) {
            kept.push((index, frame));
        } else {
            tracing::info!(
                "calibration frame {} points to a file another row already covers ({}); using it once",
                frame.frame_uuid,
                frame.source_path.display()
            );
        }
    }
    kept.sort_by_key(|(index, _)| *index);
    kept.truncate(MAX_MASTER_FRAMES);
    *frames = kept.into_iter().map(|(_, frame)| frame).collect();
    missing
}

pub(super) fn calibration_file_matches(frame: &CalibrationFrame, path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let meta = crate::frame_headers::read_frame_meta(path);
    if !meta.readable || kind_from_meta(&meta) != Some(frame.kind) {
        return false;
    }
    // The catalog row is the reference and the file on disk the candidate:
    // a file that does not record a setting cannot prove it is this frame.
    let hard_matches = signature_sensor_matches(&frame_signature(frame), &light_signature(&meta));
    if !hard_matches {
        return false;
    }
    match frame.kind {
        CalibrationKind::Bias => true,
        // A file is held to its own row by the default tolerances: this asks
        // whether it is the frame the row describes, not whether it suits a
        // light.
        CalibrationKind::Dark | CalibrationKind::DarkFlat => {
            exposure_matches(frame.exposure_s, meta.exposure_s)
                && temperature_matches(frame.camera_temp, meta.camera_temp, rules::defaults())
        }
        // Filter, telescope and focal length, as before — and now the
        // rotator angle too, which the written-out version here omitted. A
        // flat shot at a different angle is not the frame this row describes,
        // and an angle neither side recorded still matches.
        CalibrationKind::Flat => seiza_calibration::optics_match(
            &frame_signature(frame).seiza,
            &light_signature(&meta).seiza,
            &rules::defaults().tolerances(),
        ),
    }
}

fn format_number(value: Option<f64>) -> String {
    value
        .map(|value| {
            if value.fract().abs() < f64::EPSILON {
                format!("{value:.0}")
            } else {
                format!("{value:.3}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_string()
            }
        })
        .unwrap_or_else(|| "unknown".into())
}

#[cfg(test)]
mod tests;
