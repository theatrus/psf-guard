//! Lights catalogued twice because their file was renamed after it was
//! imported (#1020). An import knows a light by its file name, so a renamed
//! file looked new: it became a second light, and the first light's file
//! was gone, so the first light showed as "Catalog only".
//!
//! - An import that has seen every image folder gives a renamed file the
//!   row of the light whose file is gone ([`relink_renamed`]), instead of a
//!   second row. The row keeps its id, guid and grade.
//! - [`plan`] finds the twins earlier imports left, and [`merge`] folds each
//!   into the first light: the first light takes the renamed file, and the
//!   twin's grade when it has none of its own. The twin's row is removed,
//!   with a record so that a sync does not bring it back.
//! - Either way the light's new name is recorded beside the name it had.
//!   A sync from the light's source, a rig or Target Scheduler, sends the
//!   old name again: the light keeps its new one ([`synced_metadata`]), and
//!   a peer that pulls this catalog gets the old one
//!   ([`exported_metadata`]), which is what its own copy of the file has.
//!
//! Two rows are the same exposure when calibrated-copy pairing would say so:
//! the same capture time, exposure, filter and target. A pair also needs
//! different file names, with one file found and the other not. Anything
//! less certain is left alone, and [`plan`] reports why.

use psf_stacking::ids::{ImageId, ProjectId, TargetId};
use psf_stacking::ts_schema::has_column;
use psf_stacking::ts_schema::table_exists;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::Serialize;

use crate::frame_derivatives::{
    identities_match, identities_match_ignoring_target, identity_of, light_identity, FrameIdentity,
};
use psf_stacking::directory_tree::DirectoryTree;
use psf_studio_core::image_io::FrameKind;

/// PSF Guard's record of each twin [`merge`] removed, so a sync from a
/// catalog that still has the twin does not bring it back. `target_guid`
/// is the target the twin was in, which
/// [`crate::imported_copies`] may delete once it has no lights; merges
/// before it was added left it empty.
const MERGED_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS psf_guard_merged_light (
    removed_guid TEXT PRIMARY KEY NOT NULL,
    removed_id INTEGER NOT NULL,
    kept_guid TEXT NOT NULL,
    file_name TEXT NOT NULL,
    merged_at INTEGER NOT NULL,
    target_guid TEXT
)";

/// PSF Guard's record of each light it moved to a renamed file: the name
/// the light had before, which its source still knows, and the name it has
/// here.
const RENAMED_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS psf_guard_renamed_light (
    guid TEXT PRIMARY KEY NOT NULL,
    source_name TEXT NOT NULL,
    file_name TEXT NOT NULL,
    renamed_at INTEGER NOT NULL
)";

/// Whether a light's file can be found, from the `FileName` its row
/// records. Cloned into import options, so it owns what it looks in.
#[derive(Clone)]
pub struct FileFinder(Arc<dyn Fn(&str) -> bool + Send + Sync>);

impl FileFinder {
    pub fn new(found: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(found))
    }

    /// Look for a light's file as the server does: at the recorded path, by
    /// name in the directory tree, and at the top of each image folder.
    /// `walked` adds the lower-case names a walk of the folders just found,
    /// which a tree built before the walk may lack.
    pub fn in_folders(
        tree: Option<Arc<DirectoryTree>>,
        roots: Vec<PathBuf>,
        walked: Option<HashSet<String>>,
    ) -> Self {
        Self::new(move |file_name| {
            let name = base_name(file_name);
            if name.is_empty() {
                return false;
            }
            std::path::Path::new(file_name).is_file()
                || walked
                    .as_ref()
                    .is_some_and(|walked| walked.contains(&name.to_lowercase()))
                || tree
                    .as_ref()
                    .and_then(|tree| tree.find_file(name))
                    .is_some_and(|paths| paths.iter().any(|path| path.is_file()))
                || roots.iter().any(|root| root.join(name).is_file())
        })
    }

    pub fn found(&self, file_name: &str) -> bool {
        (self.0)(file_name)
    }
}

impl std::fmt::Debug for FileFinder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileFinder")
    }
}

/// A light this catalog moved to a renamed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    /// The name the light had before, which its source still sends.
    pub source_name: String,
    /// The name it has here.
    pub file_name: String,
}

/// The lights this catalog moved to a renamed file, by guid.
pub fn renamed(conn: &Connection) -> Result<HashMap<String, Renamed>> {
    if !table_exists(conn, "psf_guard_renamed_light") {
        return Ok(HashMap::new());
    }
    let mut statement =
        conn.prepare("SELECT guid, source_name, file_name FROM psf_guard_renamed_light")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get(0)?,
            Renamed {
                source_name: row.get(1)?,
                file_name: row.get(2)?,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Record that a light now uses `file_name`. A light renamed again keeps
/// the name it had first: that is the one its source knows.
fn record_rename(
    conn: &Connection,
    guid: &str,
    old_name: &str,
    file_name: &str,
    at: i64,
) -> Result<()> {
    conn.execute_batch(RENAMED_SCHEMA)?;
    conn.execute(
        "INSERT INTO psf_guard_renamed_light (guid, source_name, file_name, renamed_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (guid) DO UPDATE
             SET file_name = excluded.file_name, renamed_at = excluded.renamed_at",
        params![guid, old_name, file_name, at],
    )?;
    Ok(())
}

fn file_name_in(metadata: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(metadata)
        .ok()?
        .get("FileName")?
        .as_str()
        .map(str::to_string)
}

/// The metadata with another `FileName`, written as the renames wrote it,
/// so a sync that changes nothing else finds the row unchanged.
fn with_file_name(conn: &Connection, metadata: &str, file_name: &str) -> Result<String> {
    Ok(conn.query_row(
        "SELECT json_set(?1, '$.FileName', ?2)",
        params![metadata, file_name],
        |row| row.get(0),
    )?)
}

/// What a sync writes for a light this catalog renamed, given the metadata
/// its source sent: the metadata with this catalog's name while the source
/// sends the name the light had before. `None` leaves the metadata as it
/// came. When the source sends a name that is neither, it renamed the file
/// itself: its name stands, and the record goes.
pub fn synced_metadata(
    conn: &Connection,
    guid: &str,
    renamed: &Renamed,
    incoming: &str,
) -> Result<Option<String>> {
    let Some(name) = file_name_in(incoming) else {
        return Ok(None);
    };
    if same_name(&name, &renamed.source_name) {
        return with_file_name(conn, incoming, &renamed.file_name).map(Some);
    }
    if !same_name(&name, &renamed.file_name) {
        conn.execute(
            "DELETE FROM psf_guard_renamed_light WHERE guid = ?1",
            [guid],
        )?;
    }
    Ok(None)
}

/// What an export sends for a light this catalog renamed: its metadata
/// under the name it had before, which a peer's own copy of the file has.
/// `None` leaves the metadata as it is.
pub fn exported_metadata(
    conn: &Connection,
    renamed: &Renamed,
    metadata: &str,
) -> Result<Option<String>> {
    match file_name_in(metadata) {
        Some(name) if same_name(&name, &renamed.file_name) => {
            with_file_name(conn, metadata, &renamed.source_name).map(Some)
        }
        _ => Ok(None),
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// A file name without its folders, across either separator: Target
/// Scheduler records the capture computer's path.
pub fn base_name(file_name: &str) -> &str {
    file_name.rsplit(['/', '\\']).next().unwrap_or(file_name)
}

/// One catalogued light, as a pair shows it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "RenamedLight")]
pub struct Light {
    pub id: ImageId,
    pub guid: String,
    pub file_name: String,
    pub target: Option<String>,
    /// `gradingStatus`: 0 pending, 1 accepted, 2 rejected.
    pub grade: i64,
    pub reject_reason: Option<String>,
    /// What the light's cache files are keyed by, beside its id.
    #[serde(skip)]
    pub project_id: Option<ProjectId>,
    #[serde(skip)]
    pub target_id: Option<TargetId>,
    #[serde(skip)]
    pub exposure_id: Option<i64>,
    /// Whether N.I.N.A. recorded the light, as Target Scheduler does,
    /// rather than a PSF Guard import; see [`recorded_by_nina`].
    #[serde(skip)]
    pub recorded_by_nina: bool,
    #[serde(skip)]
    pub identity: FrameIdentity,
    #[serde(skip)]
    pub readings: RigReadings,
}

/// Readings a frame's metadata repeats from the rig at the moment of
/// capture. N.I.N.A. writes them into Target Scheduler's record and into
/// the file's headers, which an import reads. A focuser position belongs
/// to one rig, and the airmass to where it pointed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RigReadings {
    pub airmass: Option<f64>,
    pub focuser_position: Option<i64>,
}

/// Two writers round the airmass differently; two rigs on different
/// targets differ by far more.
const AIRMASS_TOLERANCE: f64 = 0.001;

impl RigReadings {
    fn of_metadata(metadata: &serde_json::Value) -> Self {
        let number = |key: &str| metadata.get(key).and_then(serde_json::Value::as_f64);
        RigReadings {
            airmass: number("Airmass").filter(|airmass| *airmass >= 1.0),
            focuser_position: number("FocuserPosition")
                .filter(|position| position.is_finite())
                .map(|position| position.round() as i64),
        }
    }

    /// Whether these readings show the same frame as `other`: both give at
    /// least one of them, and every reading both give agrees.
    fn corroborate(&self, other: &Self) -> bool {
        let airmass = match (self.airmass, other.airmass) {
            (Some(left), Some(right)) => Some((left - right).abs() <= AIRMASS_TOLERANCE),
            _ => None,
        };
        let focuser = match (self.focuser_position, other.focuser_position) {
            (Some(left), Some(right)) => Some(left == right),
            _ => None,
        };
        match (airmass, focuser) {
            (None, None) => false,
            (airmass, focuser) => airmass.unwrap_or(true) && focuser.unwrap_or(true),
        }
    }
}

/// Whether a light's metadata came from N.I.N.A. Target Scheduler writes
/// every field of N.I.N.A.'s image metadata, `GuidingRMS` among them, even
/// for an unguided frame. PSF Guard never writes that field: an import,
/// remote uploads included, fills only what the file's headers give; the
/// quality scan adds star counts and HFR; and a sync or a restore copies
/// the metadata it was sent.
fn recorded_by_nina(metadata: &serde_json::Value) -> bool {
    metadata.get("GuidingRMS").is_some()
}

/// Whether two lights are the same exposure. Target Scheduler's record of
/// a frame and an import's copy of it sit in different targets, which
/// N.I.N.A. and the import may name differently, and a target renamed in
/// N.I.N.A. changes only Target Scheduler's side. Between those two a
/// different target name still matches when the rig's readings agree; see
/// [`RigReadings::corroborate`].
fn same_exposure(left: &Light, right: &Light) -> bool {
    identities_match(&left.identity, &right.identity)
        || (left.recorded_by_nina != right.recorded_by_nina
            && left.readings.corroborate(&right.readings)
            && identities_match_ignoring_target(&left.identity, &right.identity))
}

/// [`recorded_by_nina`] for metadata as a row stores it.
pub fn metadata_recorded_by_nina(metadata: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(metadata)
        .is_ok_and(|metadata| recorded_by_nina(&metadata))
}

/// Create `psf_guard_merged_light`, or give an older one its target column.
fn ensure_merged_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(MERGED_SCHEMA)?;
    if !has_column(conn, "psf_guard_merged_light", "target_guid") {
        conn.execute_batch("ALTER TABLE psf_guard_merged_light ADD COLUMN target_guid TEXT")?;
    }
    Ok(())
}

/// Record that the light `removed_guid` became `kept_guid`, so a sync from
/// a catalog that still has it does not bring it back. `target_id` is the
/// target the light was in; [`crate::imported_copies`] may delete it once
/// it has no lights.
pub fn record_merged(
    conn: &Connection,
    removed_guid: &str,
    removed_id: i64,
    kept_guid: &str,
    file_name: &str,
    target_id: Option<i64>,
    now: i64,
) -> Result<()> {
    ensure_merged_schema(conn)?;
    conn.execute(
        &format!(
            "INSERT OR REPLACE INTO psf_guard_merged_light
                 (removed_guid, removed_id, kept_guid, file_name, merged_at, target_guid)
             VALUES (?1, ?2, ?3, ?4, ?5, {})",
            if has_column(conn, "target", "guid") {
                "(SELECT guid FROM target WHERE Id = ?6)"
            } else {
                "NULLIF(?6, ?6)"
            }
        ),
        params![
            removed_guid,
            removed_id,
            kept_guid,
            file_name,
            now,
            target_id
        ],
    )?;
    Ok(())
}

/// A light whose file is gone, and the twin an import made of its renamed
/// file.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct RenamedPair {
    /// The first light. It keeps its id and guid and takes the twin's file.
    pub kept: Light,
    /// The second light, which is removed.
    pub twin: Light,
    /// Other copies of the first light: the same file name, their file gone
    /// too. A merge of two catalogs that hold the same frames under
    /// different guids leaves them, and so does an import of the folder
    /// Target Scheduler recorded the frames from. They are removed as well.
    pub copies: Vec<Light>,
    /// Other copies of the twin, under the renamed file's name, removed too.
    pub twin_copies: Vec<Light>,
    /// Whether the kept light takes a grade: it had none, and the twin or a
    /// copy has one.
    pub takes_grade: bool,
    /// The grade and reject reason it takes.
    #[serde(skip)]
    grade: Option<(i64, Option<String>)>,
}

impl RenamedPair {
    /// The lights a merge removes: the twin, then each copy.
    pub fn removed(&self) -> impl Iterator<Item = &Light> {
        std::iter::once(&self.twin)
            .chain(&self.copies)
            .chain(&self.twin_copies)
    }
}

/// Twins left alone, and why.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "HeldRenamedPair")]
pub struct HeldPair {
    pub kept: Light,
    pub twin: Light,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RenamedReport {
    pub pairs: Vec<RenamedPair>,
    pub held: Vec<HeldPair>,
}

/// What [`merge`] did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct MergeOutcome {
    pub merged: Vec<RenamedPair>,
    pub held: Vec<HeldPair>,
}

fn strings(conn: &Connection, table: &str, sql: &str) -> Result<HashSet<String>> {
    if !table_exists(conn, table) {
        return Ok(HashSet::new());
    }
    let mut statement = conn.prepare(sql)?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What else the catalog records about its lights that decides whether a
/// row may take a file over or be removed.
pub struct Records {
    /// Lights moved to the reject archive: their file is elsewhere.
    archived: HashSet<String>,
    /// Lights that arrived by remote upload, found through their record.
    uploaded: HashSet<String>,
    /// Lights catalogued from a calibrated copy: the row's file is the copy.
    from_copy: HashSet<String>,
    /// Lights with calibrated or registered copies recorded against them.
    with_copies: HashSet<String>,
}

impl Records {
    pub fn read(conn: &Connection) -> Result<Self> {
        Ok(Self {
            archived: strings(
                conn,
                "psf_guard_archive",
                "SELECT acquired_image_guid FROM psf_guard_archive",
            )?,
            uploaded: strings(
                conn,
                "psf_guard_remote_image_file",
                "SELECT CAST(acquiredimage_id AS TEXT) FROM psf_guard_remote_image_file",
            )?,
            from_copy: strings(
                conn,
                "psf_guard_frame_derivative",
                "SELECT acquired_image_guid FROM psf_guard_frame_derivative WHERE primary_source = 1",
            )?,
            with_copies: strings(
                conn,
                "psf_guard_frame_derivative",
                "SELECT acquired_image_guid FROM psf_guard_frame_derivative",
            )?,
        })
    }

    /// Why this light may not take a renamed file over, if it may not.
    pub fn keeps_own_file(&self, light: &Light) -> Option<&'static str> {
        if self.archived.contains(&light.guid) {
            Some("its file is in the reject archive")
        } else if self.uploaded.contains(&light.id.to_string()) {
            Some("it arrived by remote upload")
        } else if self.from_copy.contains(&light.guid) {
            Some("it was catalogued from a calibrated copy")
        } else {
            None
        }
    }

    /// Why this light may not be removed as a twin, if it may not.
    pub fn must_stay(&self, light: &Light, protected: &BTreeSet<String>) -> Option<&'static str> {
        if protected.contains(&light.guid) {
            Some("it is in a collaboration report")
        } else if self.archived.contains(&light.guid) {
            Some("its file is in the reject archive")
        } else if self.uploaded.contains(&light.id.to_string()) {
            Some("it arrived by remote upload")
        } else if self.with_copies.contains(&light.guid) {
            Some("calibrated copies are recorded against it")
        } else {
            None
        }
    }
}

/// Every light with a guid and a file name. A light without a guid cannot
/// be recorded as merged; `fill-guids` gives it one.
pub fn lights(conn: &Connection) -> Result<Vec<Light>> {
    if !has_column(conn, "acquiredimage", "guid") {
        return Ok(Vec::new());
    }
    let exposure = if has_column(conn, "acquiredimage", "exposureId") {
        "a.exposureId"
    } else {
        "NULL"
    };
    let mut statement = conn.prepare(&format!(
        "SELECT a.Id, a.guid, a.metadata, a.acquireddate, a.filtername, t.name,
                a.gradingStatus, a.rejectreason, {exposure}, a.projectId, a.targetId
         FROM acquiredimage a LEFT JOIN target t ON t.Id = a.targetId
         WHERE a.guid IS NOT NULL AND trim(a.guid) <> ''"
    ))?;
    let rows = statement.query_map([], |row| {
        let metadata = row.get::<_, Option<String>>(2)?.unwrap_or_default();
        let target: Option<String> = row.get(5)?;
        let identity = light_identity(&metadata, row.get(3)?, row.get(4)?, target.clone());
        let json = serde_json::from_str::<serde_json::Value>(&metadata).ok();
        let file_name = json
            .as_ref()
            .and_then(|json| {
                json.get("FileName")
                    .and_then(|name| name.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_default();
        Ok(Light {
            id: row.get(0)?,
            guid: row.get(1)?,
            file_name,
            target,
            grade: row.get::<_, Option<i64>>(6)?.unwrap_or(0),
            reject_reason: row.get(7)?,
            exposure_id: row.get(8)?,
            project_id: row.get(9)?,
            target_id: row.get(10)?,
            recorded_by_nina: json.as_ref().is_some_and(recorded_by_nina),
            readings: json
                .as_ref()
                .map(RigReadings::of_metadata)
                .unwrap_or_default(),
            identity,
        })
    })?;
    let mut lights = Vec::new();
    for light in rows {
        let light = light?;
        if !base_name(&light.file_name).is_empty() && light.identity.captured_at.is_some() {
            lights.push(light);
        }
    }
    Ok(lights)
}

fn same_name(left: &str, right: &str) -> bool {
    base_name(left).eq_ignore_ascii_case(base_name(right))
}

/// New lights that are renamed copies of a catalogued light whose file is
/// gone. Each takes that light's row: the row's `FileName` moves to the new
/// file, and its id, guid and grade stay. Returns the indices of the frames
/// placed this way.
///
/// A frame takes a row only when exactly one light is the same exposure
/// under another name and that light's file is not found. When a matching
/// light's file is found, the frame is a copy of a light the catalog
/// already sees, and the import decides about it as before.
pub fn relink_renamed(
    conn: &Connection,
    frames: &[psf_stacking::frame_headers::FrameMeta],
    finder: &FileFinder,
) -> Result<Vec<usize>> {
    let candidates: Vec<(usize, FrameIdentity)> = frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| frame.class.kind == FrameKind::Raw && !frame.processed)
        .map(|(index, frame)| (index, identity_of(frame)))
        .filter(|(_, identity)| identity.captured_at.is_some())
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let seconds: HashSet<i64> = candidates
        .iter()
        .filter_map(|(_, identity)| identity.captured_at.map(|at| at.seconds))
        .collect();
    let catalogued: Vec<Light> = lights(conn)?
        .into_iter()
        .filter(|light| {
            light
                .identity
                .captured_at
                .is_some_and(|at| seconds.contains(&at.seconds))
        })
        .collect();
    if catalogued.is_empty() {
        return Ok(Vec::new());
    }
    let records = Records::read(conn)?;
    let mut taken: HashSet<ImageId> = HashSet::new();
    let mut relinked = Vec::new();
    for (index, identity) in candidates {
        let frame = &frames[index];
        let path = frame.path.to_string_lossy();
        let readings = RigReadings {
            airmass: frame.airmass,
            focuser_position: frame.focuser_position,
        };
        // A file keeps the target name it was taken under; Target
        // Scheduler's record follows a rename in N.I.N.A.
        let matches: Vec<&Light> = catalogued
            .iter()
            .filter(|light| {
                (identities_match(&light.identity, &identity)
                    || (light.recorded_by_nina
                        && light.readings.corroborate(&readings)
                        && identities_match_ignoring_target(&light.identity, &identity)))
                    && !same_name(&light.file_name, &path)
            })
            .collect();
        let [light] = matches.as_slice() else {
            continue;
        };
        if taken.contains(&light.id)
            || records.keeps_own_file(light).is_some()
            || finder.found(&light.file_name)
        {
            continue;
        }
        conn.execute(
            "UPDATE acquiredimage SET metadata = json_set(metadata, '$.FileName', ?1)
             WHERE Id = ?2",
            params![path, light.id],
        )?;
        record_rename(conn, &light.guid, &light.file_name, &path, now())?;
        taken.insert(light.id);
        relinked.push(index);
    }
    Ok(relinked)
}

/// The twins in the catalog: each light whose file is gone, with the one
/// light an import made of its renamed file. `protected` lists guids a
/// collaboration report names, which stay.
pub fn plan(
    conn: &Connection,
    finder: &FileFinder,
    protected: &BTreeSet<String>,
) -> Result<RenamedReport> {
    let mut report = RenamedReport::default();
    let all = lights(conn)?;
    let mut by_second: HashMap<i64, Vec<usize>> = HashMap::new();
    for (index, light) in all.iter().enumerate() {
        if let Some(at) = light.identity.captured_at {
            by_second.entry(at.seconds).or_default().push(index);
        }
    }
    let records = Records::read(conn)?;
    let mut found: HashMap<ImageId, bool> = HashMap::new();
    let mut is_found = |light: &Light| {
        *found
            .entry(light.id)
            .or_insert_with(|| finder.found(&light.file_name))
    };
    let mut groups: Vec<Vec<usize>> = by_second
        .into_values()
        .filter(|group| group.len() > 1)
        .collect();
    groups.sort();
    for group in groups {
        // Within one capture second: the lights that are the same exposure,
        // and those of them under another name.
        let matches = |index: usize| -> Vec<usize> {
            group
                .iter()
                .copied()
                .filter(|other| *other != index && same_exposure(&all[index], &all[*other]))
                .collect()
        };
        let twins_of = |index: usize| -> Vec<usize> {
            matches(index)
                .into_iter()
                .filter(|other| !same_name(&all[index].file_name, &all[*other].file_name))
                .collect()
        };
        for &index in &group {
            if is_found(&all[index]) {
                continue;
            }
            let twins = twins_of(index);
            let present: Vec<usize> = twins
                .iter()
                .copied()
                .filter(|twin| is_found(&all[*twin]))
                .collect();
            // The renamed file, catalogued once or more. Files of two names
            // are copies of a light the catalog already sees, which the
            // import decided about.
            let Some(twin_index) = present.iter().copied().min_by_key(|twin| all[*twin].id) else {
                continue;
            };
            if !present
                .iter()
                .all(|other| same_name(&all[*other].file_name, &all[twin_index].file_name))
            {
                continue;
            }
            let twin = &all[twin_index];
            // The first light, catalogued once or more: a merge of two
            // catalogs that hold the same frames under different guids
            // leaves copies under its name, and so does a folder imported
            // beside Target Scheduler's own record of it. One of them
            // stays: one that must not be removed, then the one N.I.N.A.
            // recorded, whose exposure plan counted the frame, then one in
            // the renamed file's target, then the oldest. Only its turn
            // reports the group.
            let firsts: Vec<usize> = std::iter::once(index)
                .chain(matches(index).into_iter().filter(|other| {
                    same_name(&all[index].file_name, &all[*other].file_name)
                        && !is_found(&all[*other])
                }))
                .collect();
            let keeper = firsts.iter().copied().min_by_key(|first| {
                let light = &all[*first];
                (
                    records.keeps_own_file(light).is_some(),
                    records.must_stay(light, protected).is_none(),
                    !light.recorded_by_nina,
                    light.target_id != twin.target_id,
                    light.id,
                )
            });
            if keeper != Some(index) {
                continue;
            }
            let kept = &all[index];
            let hold = |reason: String| HeldPair {
                kept: kept.clone(),
                twin: twin.clone(),
                reason,
            };
            if twins.len() > present.len() {
                report.held.push(hold(
                    "more than one light is this exposure under another name".into(),
                ));
                continue;
            }
            // Every light that is this exposure must be one of these, or
            // which is which is a guess.
            let members: BTreeSet<usize> = firsts.iter().chain(&present).copied().collect();
            if !members
                .iter()
                .all(|member| matches(*member).iter().all(|other| members.contains(other)))
            {
                report.held.push(hold(
                    "it matches lights that are not copies of one another".into(),
                ));
                continue;
            }
            if let Some(reason) = records.keeps_own_file(kept) {
                report
                    .held
                    .push(hold(format!("the first light stays: {reason}")));
                continue;
            }
            let copies: Vec<&Light> = firsts
                .iter()
                .filter(|first| **first != index)
                .map(|first| &all[*first])
                .collect();
            let twin_copies: Vec<&Light> = present
                .iter()
                .filter(|other| **other != twin_index)
                .map(|other| &all[*other])
                .collect();
            if let Some(reason) = records.must_stay(twin, protected) {
                report
                    .held
                    .push(hold(format!("the second light stays: {reason}")));
                continue;
            }
            if let Some(reason) = copies
                .iter()
                .chain(&twin_copies)
                .find_map(|copy| records.must_stay(copy, protected))
            {
                report
                    .held
                    .push(hold(format!("a copy of one of the lights stays: {reason}")));
                continue;
            }
            let group_lights = || {
                std::iter::once(kept)
                    .chain(std::iter::once(twin))
                    .chain(copies.iter().copied())
                    .chain(twin_copies.iter().copied())
            };
            let grades: BTreeSet<i64> = group_lights()
                .map(|light| light.grade)
                .filter(|grade| *grade != 0)
                .collect();
            if grades.len() > 1 {
                report
                    .held
                    .push(hold(if copies.is_empty() && twin_copies.is_empty() {
                        "the two lights have different grades; grade one to match the other".into()
                    } else {
                        "the lights have different grades; grade them to match".into()
                    }));
                continue;
            }
            // A first light with no grade takes the one grade the others
            // have, the twin's first.
            let grade = (kept.grade == 0)
                .then(|| group_lights().find(|light| light.grade != 0))
                .flatten()
                .map(|light| (light.grade, light.reject_reason.clone()));
            report.pairs.push(RenamedPair {
                kept: kept.clone(),
                twin: twin.clone(),
                copies: copies.into_iter().cloned().collect(),
                twin_copies: twin_copies.into_iter().cloned().collect(),
                takes_grade: grade.is_some(),
                grade,
            });
        }
    }
    report.pairs.sort_by_key(|pair| pair.kept.id);
    report.held.sort_by_key(|held| held.kept.id);
    Ok(report)
}

/// What removing a light that is a copy of another touches: the light's
/// own row and thumbnails, and what PSF Guard keeps about it. Read once per
/// transaction.
pub struct LightRemoval {
    tables: HashSet<&'static str>,
    has_exposure_plans: bool,
}

impl LightRemoval {
    pub fn new(tx: &Connection) -> Result<Self> {
        ensure_merged_schema(tx)?;
        let tables = [
            "imagedata",
            "psf_guard_rejected_at",
            "psf_guard_flat_light_choice",
            "psf_guard_flat_light_angle",
            "psf_guard_ts_sync_grade",
            "psf_guard_ts_sync_pending",
            "psf_guard_renamed_light",
        ]
        .into_iter()
        .filter(|table| table_exists(tx, table))
        .collect();
        Ok(Self {
            tables,
            has_exposure_plans: has_column(tx, "exposureplan", "acquired"),
        })
    }

    /// Remove `removed`, a copy of `kept`, and record it so that a sync
    /// does not bring it back. A flat chosen by hand for it moves to
    /// `kept`; everything else PSF Guard kept about it goes.
    pub fn remove(&self, tx: &Connection, kept: &Light, removed: &Light, now: i64) -> Result<()> {
        // A flat chosen by hand for a removed light applies to the light it was.
        if self.tables.contains("psf_guard_flat_light_choice") {
            tx.execute(
                "UPDATE OR IGNORE psf_guard_flat_light_choice SET light_guid = ?1
                 WHERE light_guid = ?2",
                params![kept.guid, removed.guid],
            )?;
        }
        for (table, key, value) in [
            ("imagedata", "acquiredimageid", removed.id.to_string()),
            (
                "psf_guard_rejected_at",
                "acquired_image_guid",
                removed.guid.clone(),
            ),
            (
                "psf_guard_flat_light_choice",
                "light_guid",
                removed.guid.clone(),
            ),
            (
                "psf_guard_flat_light_angle",
                "light_id",
                removed.id.to_string(),
            ),
            ("psf_guard_ts_sync_grade", "guid", removed.guid.clone()),
            ("psf_guard_ts_sync_pending", "guid", removed.guid.clone()),
            ("psf_guard_renamed_light", "guid", removed.guid.clone()),
        ] {
            if self.tables.contains(table) {
                tx.execute(
                    &format!("DELETE FROM \"{table}\" WHERE CAST(\"{key}\" AS TEXT) = ?1"),
                    [value],
                )?;
            }
        }
        tx.execute("DELETE FROM acquiredimage WHERE Id = ?1", [removed.id])?;
        record_merged(
            tx,
            &removed.guid,
            removed.id.into(),
            &kept.guid,
            &removed.file_name,
            removed.target_id.map(i64::from),
            now,
        )
    }

    /// Take a removed light out of its exposure plan's acquired count, and
    /// out of its accepted count too when `accepted` says so.
    pub fn uncount(&self, tx: &Connection, removed: &Light, accepted: bool) -> Result<()> {
        let Some(exposure_id) = removed.exposure_id.filter(|_| self.has_exposure_plans) else {
            return Ok(());
        };
        tx.execute(
            "UPDATE exposureplan SET acquired = acquired - 1 WHERE Id = ?1 AND acquired > 0",
            [exposure_id],
        )?;
        if accepted {
            tx.execute(
                "UPDATE exposureplan SET accepted = accepted - 1 WHERE Id = ?1 AND accepted > 0",
                [exposure_id],
            )?;
        }
        Ok(())
    }
}

/// Fold each twin [`plan`] finds now into its first light, in one
/// transaction. The plan is made again inside it, so what merges is what
/// the catalog holds at that moment.
pub fn merge(
    conn: &mut Connection,
    finder: &FileFinder,
    protected: &BTreeSet<String>,
) -> Result<MergeOutcome> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let report = plan(&tx, finder, protected)?;
    if report.pairs.is_empty() {
        return Ok(MergeOutcome {
            merged: Vec::new(),
            held: report.held,
        });
    }
    let now = now();
    let removal = LightRemoval::new(&tx)?;
    for pair in &report.pairs {
        let (kept, twin) = (&pair.kept, &pair.twin);
        tx.execute(
            "UPDATE acquiredimage SET metadata = json_set(metadata, '$.FileName', ?1)
             WHERE Id = ?2",
            params![twin.file_name, kept.id],
        )?;
        record_rename(&tx, &kept.guid, &kept.file_name, &twin.file_name, now)?;
        if let Some((grade, reject_reason)) = &pair.grade {
            tx.execute(
                "UPDATE acquiredimage SET gradingStatus = ?1, rejectreason = ?2 WHERE Id = ?3",
                params![grade, reject_reason, kept.id],
            )?;
        }
        for removed in pair.removed() {
            removal.remove(&tx, kept, removed, now)?;
            // The removed light counted the exposure a second time.
            removal.uncount(&tx, removed, false)?;
        }
    }
    psf_stacking::db::reconcile_accepted_counts(&tx)?;
    psf_stacking::db::record_rejection_times(&tx)?;
    tx.commit()?;
    Ok(MergeOutcome {
        merged: report.pairs,
        held: report.held,
    })
}

/// Guids of the twins [`merge`] removed, which a sync does not bring back.
pub fn merged_guids(conn: &Connection) -> Result<HashSet<String>> {
    strings(
        conn,
        "psf_guard_merged_light",
        "SELECT removed_guid FROM psf_guard_merged_light",
    )
}

/// What a merge on a database file did, and the copy taken first; no copy
/// when there was nothing to merge.
#[derive(Debug, Serialize)]
pub struct RepairOutcome {
    pub outcome: MergeOutcome,
    pub backup: Option<PathBuf>,
}

/// The whole repair on a database file: refuse a file this process cannot
/// write, copy it beside itself when there is something to merge, then
/// merge. Runs on its own connection.
pub fn repair_database(
    path: &std::path::Path,
    finder: &FileFinder,
    protected: &BTreeSet<String>,
) -> Result<RepairOutcome> {
    let mut conn = crate::ts_guids::open_existing(path, true)?;
    repair_on(&mut conn, path, finder, protected)
}

/// [`repair_database`] on `conn`, a connection to the file at `path` that
/// can write, such as the server's writer.
pub fn repair_on(
    conn: &mut rusqlite::Connection,
    path: &std::path::Path,
    finder: &FileFinder,
    protected: &BTreeSet<String>,
) -> Result<RepairOutcome> {
    if conn.is_readonly(rusqlite::MAIN_DB)? {
        anyhow::bail!(
            "{} is read only here; nothing was copied or changed",
            path.display()
        );
    }
    let report = plan(conn, finder, protected)?;
    if report.pairs.is_empty() {
        return Ok(RepairOutcome {
            outcome: MergeOutcome {
                merged: Vec::new(),
                held: report.held,
            },
            backup: None,
        });
    }
    let backup = crate::ts_guids::backup_beside_as(path, "renamed-merge")?;
    let outcome = merge(conn, finder, protected)?;
    Ok(RepairOutcome {
        outcome,
        backup: Some(backup),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rig_readings_corroborate_only_with_evidence() {
        let reading = |airmass, focuser_position| RigReadings {
            airmass,
            focuser_position,
        };
        let full = reading(Some(1.3537), Some(5735));
        assert!(full.corroborate(&reading(Some(1.35372), Some(5735))));
        assert!(full.corroborate(&reading(None, Some(5735))));
        assert!(!full.corroborate(&reading(Some(1.3537), Some(5736))));
        assert!(!full.corroborate(&reading(Some(1.41), Some(5735))));
        // No reading on both sides is no evidence.
        assert!(!full.corroborate(&reading(None, None)));
        assert!(!reading(Some(1.3537), None).corroborate(&reading(None, Some(5735))));
    }
}
