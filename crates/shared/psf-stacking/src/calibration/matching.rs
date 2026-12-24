//! Which calibration frames a light takes: the selection for one light, a
//! snapshot of the library for many lights, and the gaps a light is left
//! with.

use super::catalog::{frame_select, query_kind, row_to_frame};
use super::configure::flat_star_masking_enabled;
use super::explain::flat_near_miss_in;
use super::export::{calibration_file_matches, remap_missing_sources, remap_missing_sources_with};
use super::fingerprint::{current_file_fingerprint, selection_hash, selection_hash_with};
use super::rules::SetBy;
use super::schema::schema_supports_current_reads;
use super::{
    flat_groups, quality, rules, rules_for_light, CalibrationFrame, CalibrationInputCounts,
    CalibrationKind, CalibrationSelection, Check, CheckMode, Nights, Rules, SettingKey,
};
use crate::frame_headers::FrameMeta;
use anyhow::Result;
use rusqlite::Connection;
use seiza_calibration::library::coherent_cohort as master_subset_report;
use seiza_calibration::library::matching::Signature;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The frames a master would build from, per kind: the matching frames
/// after the same coherence rule a stack build applies, so a night whose
/// darks span two sessions counts only the session the master takes.
pub fn master_input_counts(selection: &CalibrationSelection) -> CalibrationInputCounts {
    let rules = &selection.rules;
    CalibrationInputCounts {
        bias: coherent_master_subset(CalibrationKind::Bias, &selection.bias, rules).len(),
        dark: coherent_master_subset(CalibrationKind::Dark, &selection.dark, rules).len(),
        dark_flat: coherent_master_subset(CalibrationKind::DarkFlat, &selection.dark_flat, rules)
            .len(),
        flat: coherent_master_subset(CalibrationKind::Flat, &selection.flat, rules).len(),
    }
}

/// The frames a master of `kind` takes from `frames`, given nearest first.
pub(super) fn coherent_master_subset(
    kind: CalibrationKind,
    frames: &[CalibrationFrame],
    rules: &Rules,
) -> Vec<CalibrationFrame> {
    master_subset_report(kind, frames, rules).kept
}

/// A light's settings as matching compares them.
pub(super) fn light_signature(light: &FrameMeta) -> Signature {
    seiza_calibration::library::matching::light_signature(&library_light(light))
}

/// Whether a candidate's sensor settings admit this light under its rig's
/// rules, as selection asks ([`Rules::admits_sensor`]).
pub(super) fn sensor_matches(
    light: &FrameMeta,
    candidate: &CalibrationFrame,
    rules: &Rules,
) -> bool {
    rules.admits_sensor(&library_light(light), candidate)
}

/// A light as the library matches it: its header, under its rig's key.
pub fn library_light(light: &FrameMeta) -> seiza_calibration::library::Light {
    seiza_calibration::library::Light {
        path: light.path.clone(),
        rig_uuid: rules::light_rig_uuid(light),
        camera: light.camera.clone(),
        telescope: light.telescope.clone(),
        bayer_pattern: light.bayer_pattern.clone(),
        filter: light.filter.clone(),
        width: light.width,
        height: light.height,
        channels: light.channels,
        binning_x: light.binning_x,
        binning_y: light.binning_y,
        gain: light.gain,
        offset: light.offset,
        readout_mode: light.readout_mode,
        readout_mode_name: light.readout_mode_name.clone(),
        focal_length_mm: light.focal_length_mm,
        rotator_position: light.rotator_position,
        exposure_s: light.exposure_s,
        camera_temp: light.camera_temp,
        timestamp: light.timestamp,
    }
}

pub fn select_for_light(conn: &Connection, light: &FrameMeta) -> Result<CalibrationSelection> {
    Ok(LibrarySnapshot::load(conn)?.select(light))
}

/// Every frame of a library, read once so many lights can be matched
/// against it without a query each. Matching itself is Seiza's library
/// (`seiza_calibration::library::Library`), shared with the desktop apps.
pub struct LibrarySnapshot {
    /// The frames newest first, the flat grouping book, and the responses a
    /// change's map can be made from.
    library: seiza_calibration::library::Library,
    /// The frames' stored grades and choices.
    pub(super) quality: quality::QualityIndex,
}

impl LibrarySnapshot {
    pub fn load(conn: &Connection) -> Result<Self> {
        // Not `schema_exists`: a catalog whose tables predate a column this
        // query selects has the table but not the column, and asking for it
        // fails the whole stack with a raw SQL error. Opening the catalog
        // upgrades it; one that could not be upgraded reports no
        // calibration instead.
        if !schema_supports_current_reads(conn) {
            return Ok(Self {
                library: Default::default(),
                quality: Default::default(),
            });
        }
        let mut statement = conn.prepare(&format!(
            "{} ORDER BY f.captured_at DESC, f.id DESC",
            frame_select(conn, &[])
        ))?;
        let frames = statement
            .query_map([], row_to_frame)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // Grouping that cannot be read leaves matching as it always was.
        let flat_book = flat_groups::load_book(conn).unwrap_or_else(|error| {
            tracing::debug!("flat groups unavailable: {error:#}");
            Arc::default()
        });
        // A light is promised corrected flats only when both responses of
        // the change's map are on disk, so its stack's key never names a
        // correction it did not get.
        let flat_responses = conn
            .path()
            .filter(|path| !path.is_empty())
            .and_then(|path| flat_groups::response_dir(Path::new(path)));
        let available: Vec<String> = flat_responses
            .map(|dir| {
                flat_book
                    .sessions
                    .iter()
                    .map(|session| &session.row.response_key)
                    .filter(|key| flat_groups::response_path(&dir, key).is_file())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let quality = quality::index_of(conn, &frames)?;
        Ok(Self {
            library: seiza_calibration::library::Library::new(frames, flat_book, available),
            quality,
        })
    }

    pub fn flat_book(&self) -> &Arc<flat_groups::model::Book> {
        self.library.flat_book()
    }

    /// The library itself, for the stages that ask it directly.
    pub fn library(&self) -> &seiza_calibration::library::Library {
        &self.library
    }

    pub fn frames(&self) -> &[CalibrationFrame] {
        self.library.frames()
    }

    pub(super) fn of_kind(&self, kind: CalibrationKind) -> impl Iterator<Item = &CalibrationFrame> {
        self.frames().iter().filter(move |frame| frame.kind == kind)
    }

    /// What a stack would match to `light`: [`select_for_light`] without
    /// reading the catalog again, by the rules of the light's rig.
    pub fn select(&self, light: &FrameMeta) -> CalibrationSelection {
        self.select_with(light, rules_for_light(light))
    }

    /// [`Self::select`] by the given rules.
    pub fn select_with(&self, light: &FrameMeta, rules: Arc<Rules>) -> CalibrationSelection {
        self.library.select(&library_light(light), rules)
    }

    /// What a person can choose for this light's flats, with measured
    /// grouping: the changes it can be put on a side of and the groups it
    /// can take. `selected` is its selection.
    pub fn flat_choice_options(
        &self,
        light: &FrameMeta,
        selected: &CalibrationSelection,
    ) -> Option<flat_groups::ChoiceOptions> {
        let rules = &selected.rules;
        let book = self.flat_book();
        if rules.flat_grouping != rules::FlatGrouping::Measured || book.families.is_empty() {
            return None;
        }
        let rig = rules::light_rig_uuid(light);
        let choices = self.light_choices(light, rules);
        // The changes its flats were chosen around.
        let mut around: HashSet<String> = HashSet::new();
        let mut basis = Some(&selected.flat_basis);
        while let Some(current) = basis {
            if let Some(event) = current.event() {
                around.insert(event.key.clone());
            }
            basis = match current {
                flat_groups::FlatBasis::Undetermined { then, .. } => then.as_deref(),
                _ => None,
            };
        }
        let changes = match light.timestamp {
            Some(at) => book
                .events
                .iter()
                .enumerate()
                .filter(|(_, event)| {
                    event.rig_uuid == rig && event.applies_to(light.filter.as_deref())
                })
                .filter_map(|(index, event)| {
                    let chosen = choices.side_of(index);
                    let inside = event.side_of(at).is_none();
                    if !(inside || chosen.is_some() || around.contains(&event.key)) {
                        return None;
                    }
                    let placement = book.place(event, at);
                    let note = flat_groups::event_note(event);
                    Some(flat_groups::ChangeOption {
                        key: event.key.clone(),
                        start: event.start,
                        end: event.end,
                        what: note.what,
                        camera_side: event.camera_side,
                        filters: note.filters.iter().map(|f| f.to_uppercase()).collect(),
                        side: placement.side(),
                        by: placement.name(),
                        chosen,
                        inside,
                    })
                })
                .collect(),
            None => Vec::new(),
        };
        let mut families = self.flat_family_compatible(light, rules);
        if let Some(pick) = &choices.group
            && !families.contains(&pick.family)
        {
            families.push(pick.family);
        }
        let current_family = selected
            .flat_family
            .as_ref()
            .and_then(|family| book.families.iter().position(|f| f.key == family.key));
        let in_use: HashSet<usize> = selected
            .flat
            .iter()
            .filter_map(|frame| book.session_of_frame(&frame.frame_uuid))
            .collect();
        let mut groups = Vec::new();
        for family in families {
            for (index, sessions) in book.families[family].groups.iter().enumerate() {
                let Some(note) = flat_groups::GroupNote::of(book, family, index) else {
                    continue;
                };
                groups.push((
                    Some(family) == current_family,
                    flat_groups::GroupOption {
                        response_key: book.sessions[sessions[0]].row.response_key.clone(),
                        family: note.family,
                        first_night: note.first_night,
                        last_night: note.last_night,
                        sessions: note.sessions,
                        current: sessions.iter().any(|s| in_use.contains(s)),
                        chosen: choices
                            .group
                            .as_ref()
                            .is_some_and(|pick| pick.family == family && pick.group == index),
                    },
                ));
            }
        }
        // The groups it takes now first, then its own family's, newest
        // first.
        groups.sort_by(|(a_own, a), (b_own, b)| {
            b.current
                .cmp(&a.current)
                .then(b_own.cmp(a_own))
                .then(a.family.cmp(&b.family))
                .then(b.last_night.cmp(&a.last_night))
        });
        Some(flat_groups::ChoiceOptions {
            changes,
            groups: groups.into_iter().map(|(_, group)| group).collect(),
        })
    }

    /// A person's choices for this light's flats, resolved against the
    /// book. Grouping by time keeps every choice and applies none.
    fn light_choices(
        &self,
        light: &FrameMeta,
        rules: &Rules,
    ) -> flat_groups::overrides::ResolvedChoices {
        self.library.light_choices(&library_light(light), rules)
    }

    /// The response families whose flats could serve `light`, at any angle.
    pub fn flat_family_compatible(&self, light: &FrameMeta, rules: &Rules) -> Vec<usize> {
        self.library
            .flat_family_compatible(&library_light(light), rules)
    }
}

pub fn selection_fingerprint(
    conn: &Connection,
    light_path: &Path,
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
) -> Result<String> {
    selection_fingerprint_with_masking(
        conn,
        light_path,
        directory_tree,
        flat_star_masking_enabled(),
    )
}

pub fn selection_fingerprint_with_masking(
    conn: &Connection,
    light_path: &Path,
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    flat_star_masking: bool,
) -> Result<String> {
    let light = crate::frame_headers::read_frame_meta(light_path);
    let mut selected = select_for_light(conn, &light)?;
    remap_missing_sources(&mut selected, directory_tree);
    Ok(selection_hash(&selected, flat_star_masking))
}

/// What [`LightMatcher::light_calibration`] finds for one light.
#[derive(Debug, Clone)]
pub struct LightCalibration {
    /// The calibration frames selected for the light, as a hash.
    pub fingerprint: String,
    /// Why the light cannot be calibrated properly, when it cannot.
    pub gap: Option<String>,
    /// The light's headers.
    pub light: FrameMeta,
}

/// Many lights matched against the library, as a stack build prepares
/// them: the library read once, and each calibration file's header read
/// and fingerprint taken once however many lights it serves. Only loading reads the catalog, so
/// a caller can let the connection go before the file reads.
pub struct LightMatcher {
    pub(super) snapshot: LibrarySnapshot,
    pub(super) flats: Vec<CalibrationFrame>,
    /// Loaded only for a stack that leaves out lights the library cannot
    /// calibrate properly; an export judges against its own.
    nights: Option<Nights>,
    /// Whether the file at a path is the frame of a row, by row and path.
    checked: HashMap<(i64, PathBuf), bool>,
    /// Each file's fingerprint as it stands, by path.
    fingerprints: HashMap<PathBuf, Option<String>>,
}

impl LightMatcher {
    /// `gaps`: also load what judging a gap needs (see [`calibration_gap`]).
    pub fn load(conn: &Connection, gaps: bool) -> Result<Self> {
        let snapshot = LibrarySnapshot::load(conn)?;
        let flats = snapshot.of_kind(CalibrationKind::Flat).cloned().collect();
        Ok(Self {
            snapshot,
            flats,
            nights: gaps.then(|| Nights::load(conn)),
            checked: HashMap::new(),
            fingerprints: HashMap::new(),
        })
    }

    /// How the library calibrates a light, from one header read. The gap is
    /// looked for when `gaps` asks and the matcher loaded them.
    pub fn light_calibration(
        &mut self,
        light_path: &Path,
        directory_tree: Option<&crate::directory_tree::DirectoryTree>,
        flat_star_masking: bool,
        gaps: bool,
    ) -> Result<LightCalibration> {
        let light = crate::frame_headers::read_frame_meta(light_path);
        let mut selected = self.snapshot.select(&light);
        let gap = if gaps {
            self.gap(&light, &selected)?
        } else {
            None
        };
        self.verify(&mut selected, directory_tree);
        let fingerprints = &mut self.fingerprints;
        let hash = selection_hash_with(&selected, flat_star_masking, &mut |path| {
            fingerprints
                .entry(path.to_path_buf())
                .or_insert_with(|| current_file_fingerprint(path))
                .clone()
        });
        Ok(LightCalibration {
            fingerprint: hash,
            gap,
            light,
        })
    }

    /// [`calibration_gap`] from what the matcher loaded: `None` when it
    /// loaded no gaps.
    fn gap(&self, light: &FrameMeta, selected: &CalibrationSelection) -> Result<Option<String>> {
        let Some(nights) = &self.nights else {
            return Ok(None);
        };
        Ok(
            calibration_gaps(light, selected, nights, || Ok(self.flats.as_slice()))?
                .into_iter()
                .find(|gap| gap.mode == CheckMode::Flag)
                .map(|gap| gap.reason),
        )
    }

    /// [`select_for_light`] and [`remap_missing_sources`] for one light.
    pub fn select_verified(
        &mut self,
        light: &FrameMeta,
        directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    ) -> CalibrationSelection {
        let mut selected = self.snapshot.select(light);
        self.verify(&mut selected, directory_tree);
        selected
    }

    /// [`remap_missing_sources`] with each file checked once: the paths of
    /// the frames it dropped because their file is missing, unreadable or
    /// not the frame its row describes.
    pub(super) fn verify(
        &mut self,
        selected: &mut CalibrationSelection,
        directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    ) -> Vec<PathBuf> {
        let checked = &mut self.checked;
        remap_missing_sources_with(selected, directory_tree, &mut |frame, path| {
            *checked
                .entry((frame.id, path.to_path_buf()))
                .or_insert_with(|| calibration_file_matches(frame, path))
        })
    }
}

/// Why a light cannot be calibrated properly, in a few words, or `None`.
///
/// Three gaps count, each only where the library could have filled it:
/// no flat matches though the library holds flats for this sensor; no bias
/// or dark matches though it holds either; or the flats that match were
/// shot further from the light than its rules' flat age limit. A gap whose
/// check a person made advisory or turned off does not count. With
/// [`exclude_uncalibrated_enabled`], a stack leaves such a light out rather
/// than mix it with properly calibrated frames.
pub fn calibration_gap(
    conn: &Connection,
    light: &FrameMeta,
    selected: &CalibrationSelection,
    nights: &Nights,
) -> Result<Option<String>> {
    Ok(calibration_gaps(light, selected, nights, || {
        query_kind(conn, CalibrationKind::Flat)
    })?
    .into_iter()
    .find(|gap| gap.mode == CheckMode::Flag)
    .map(|gap| gap.reason))
}

/// [`calibration_gap`] for many lights from one read of the library, for
/// an export that judges every light it counts.
pub struct GapJudge {
    snapshot: LibrarySnapshot,
    flats: Vec<CalibrationFrame>,
    nights: Nights,
}

impl GapJudge {
    pub fn load(conn: &Connection) -> Result<Self> {
        let snapshot = LibrarySnapshot::load(conn)?;
        let flats = snapshot.of_kind(CalibrationKind::Flat).cloned().collect();
        Ok(Self {
            snapshot,
            flats,
            nights: Nights::load(conn),
        })
    }

    /// Why `light` cannot be calibrated properly, as a stack would judge it.
    pub fn gap(&self, light: &FrameMeta) -> Result<Option<String>> {
        let selected = self.snapshot.select(light);
        Ok(
            calibration_gaps(light, &selected, &self.nights, || Ok(self.flats.as_slice()))?
                .into_iter()
                .find(|gap| gap.mode == CheckMode::Flag)
                .map(|gap| gap.reason),
        )
    }
}

/// One way a light cannot be calibrated properly, and what its rules make
/// of it.
#[derive(Debug, Clone, PartialEq)]
pub struct CalibrationGap {
    /// [`Check::NoFlat`], [`Check::NoBiasOrDark`] or [`Check::StaleFlats`].
    pub check: Check,
    pub reason: String,
    pub mode: CheckMode,
}

/// Every gap a light has, in the order they are reported: no flat, then no
/// bias or dark, then flats past the age limit. Each carries its check's
/// mode, off included, so an account of the light can say what was not
/// flagged. The library's flats are read by `flats`, and only when a near
/// miss has to be looked for.
pub fn calibration_gaps<Flats: AsRef<[CalibrationFrame]>>(
    light: &FrameMeta,
    selected: &CalibrationSelection,
    nights: &Nights,
    flats: impl FnOnce() -> Result<Flats>,
) -> Result<Vec<CalibrationGap>> {
    let rules = &selected.rules;
    let mut gaps = Vec::new();
    if selected.flat.is_empty() && selected.library.flat {
        let reason = match flat_near_miss_in(flats()?.as_ref(), light, nights, rules) {
            Some(miss) => format!(
                "No matching flat: the nearest {}flats are {:.0}° off its rotation{}",
                miss.filter
                    .as_deref()
                    .map(|filter| format!("{filter} "))
                    .unwrap_or_default(),
                miss.off_by_deg,
                rules
                    .who_set(SettingKey::RotationToleranceDeg)
                    .map(|by| format!(" (limit {}°, {by})", miss.tolerance_deg))
                    .unwrap_or_default()
            ),
            None => "No matching flat".to_string(),
        };
        gaps.push(CalibrationGap {
            check: Check::NoFlat,
            reason,
            mode: rules.mode(Check::NoFlat),
        });
    }
    if selected.bias.is_empty()
        && selected.dark.is_empty()
        && (selected.library.bias || selected.library.dark)
    {
        let reason = if rules.use_darks {
            "No matching bias or dark".to_string()
        } else {
            format!(
                "No matching bias, and darks are not used ({})",
                rules
                    .who_set(SettingKey::UseDarks)
                    .unwrap_or_else(|| "set for this rig".into())
            )
        };
        gaps.push(CalibrationGap {
            check: Check::NoBiasOrDark,
            reason,
            mode: rules.mode(Check::NoBiasOrDark),
        });
    }
    let limit = rules.flat_max_age_days;
    if let Some(light_at) = light.timestamp
        && let Some(flats_at) = nearest_master_flat_at(selected, light_at)
    {
        let age = flats_at.abs_diff(light_at) as f64 / 86_400.0;
        if age > limit {
            let by = rules
                .who_set(SettingKey::FlatMaxAgeDays)
                .map(|by| format!(" {by}"))
                .unwrap_or_default();
            gaps.push(CalibrationGap {
                check: Check::StaleFlats,
                reason: format!(
                    "Its flats are {age:.0} days from it, past the {limit:.0}-day limit{by}"
                ),
                mode: rules.mode(Check::StaleFlats),
            });
        }
    }
    Ok(gaps)
}

/// The nearest dated flat that would actually contribute to this light's
/// flat master. A stack uses an external master as it is, so that master's
/// date decides. Otherwise a stack builds a master from raw frames: a median
/// can move outside the age limit when older flats join fresh ones, and
/// matching candidates that cannot join the master provide no coverage, so
/// judge the raw frames' coherent subset rather than the candidate list.
pub fn nearest_master_flat_at(selected: &CalibrationSelection, light_at: i64) -> Option<i64> {
    if let Some(master) = seiza_calibration::library::adopted_master(
        CalibrationKind::Flat,
        &selected.flat,
        &selected.flat_held_back,
        &selected.rules,
    ) {
        return master.captured_at;
    }
    let raw: Vec<CalibrationFrame> = selected
        .flat
        .iter()
        .filter(|frame| !frame.is_master)
        .cloned()
        .collect();
    coherent_master_subset(CalibrationKind::Flat, &raw, &selected.rules)
        .iter()
        .filter_map(|frame| frame.captured_at)
        .min_by_key(|at| at.abs_diff(light_at))
}

// ---------- Project calibration report ----------

#[cfg(test)]
mod tests;
