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

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::Serialize;

use crate::directory_tree::DirectoryTree;
use crate::frame_derivatives::{
    identities_match, identities_match_ignoring_target, identity_of, light_identity, FrameIdentity,
};
use crate::image_io::FrameKind;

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

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// A file name without its folders, across either separator: Target
/// Scheduler records the capture computer's path.
pub(crate) fn base_name(file_name: &str) -> &str {
    file_name.rsplit(['/', '\\']).next().unwrap_or(file_name)
}

/// One catalogued light, as a pair shows it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "RenamedLight")]
pub struct Light {
    pub id: i64,
    pub guid: String,
    pub file_name: String,
    pub target: Option<String>,
    /// `gradingStatus`: 0 pending, 1 accepted, 2 rejected.
    pub grade: i64,
    pub reject_reason: Option<String>,
    /// What the light's cache files are keyed by, beside its id.
    #[serde(skip)]
    pub project_id: Option<i64>,
    #[serde(skip)]
    pub target_id: Option<i64>,
    #[serde(skip)]
    pub(crate) exposure_id: Option<i64>,
    /// Whether N.I.N.A. recorded the light, as Target Scheduler does,
    /// rather than a PSF Guard import; see [`recorded_by_nina`].
    #[serde(skip)]
    pub(crate) recorded_by_nina: bool,
    #[serde(skip)]
    pub(crate) identity: FrameIdentity,
    #[serde(skip)]
    pub(crate) readings: RigReadings,
}

/// Readings a frame's metadata repeats from the rig at the moment of
/// capture. N.I.N.A. writes them into Target Scheduler's record and into
/// the file's headers, which an import reads. A focuser position belongs
/// to one rig, and the airmass to where it pointed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct RigReadings {
    pub(crate) airmass: Option<f64>,
    pub(crate) focuser_position: Option<i64>,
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
pub(crate) fn metadata_recorded_by_nina(metadata: &str) -> bool {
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
pub(crate) fn record_merged(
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

pub(crate) fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1")
        .and_then(|mut statement| statement.exists([table]))
        .unwrap_or(false)
}

pub(crate) fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    conn.prepare(&format!(
        "SELECT 1 FROM pragma_table_info('{table}') WHERE lower(name) = lower(?1)"
    ))
    .and_then(|mut statement| statement.exists([column]))
    .unwrap_or(false)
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
pub(crate) struct Records {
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
    pub(crate) fn read(conn: &Connection) -> Result<Self> {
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
    pub(crate) fn keeps_own_file(&self, light: &Light) -> Option<&'static str> {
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
    pub(crate) fn must_stay(
        &self,
        light: &Light,
        protected: &BTreeSet<String>,
    ) -> Option<&'static str> {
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
pub(crate) fn lights(conn: &Connection) -> Result<Vec<Light>> {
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
    frames: &[crate::commands::import::headers::FrameMeta],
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
    let mut taken: HashSet<i64> = HashSet::new();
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
    let mut found: HashMap<i64, bool> = HashMap::new();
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
pub(crate) struct LightRemoval {
    tables: HashSet<&'static str>,
    has_exposure_plans: bool,
}

impl LightRemoval {
    pub(crate) fn new(tx: &Connection) -> Result<Self> {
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
    pub(crate) fn remove(
        &self,
        tx: &Connection,
        kept: &Light,
        removed: &Light,
        now: i64,
    ) -> Result<()> {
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
            removed.id,
            &kept.guid,
            &removed.file_name,
            removed.target_id,
            now,
        )
    }

    /// Take a removed light out of its exposure plan's acquired count, and
    /// out of its accepted count too when `accepted` says so.
    pub(crate) fn uncount(&self, tx: &Connection, removed: &Light, accepted: bool) -> Result<()> {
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
    crate::db::reconcile_accepted_counts(&tx)?;
    crate::db::record_rejection_times(&tx)?;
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
    if conn.is_readonly(rusqlite::MAIN_DB)? {
        anyhow::bail!(
            "{} is read only here; nothing was copied or changed",
            path.display()
        );
    }
    let report = plan(&conn, finder, protected)?;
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
    let outcome = merge(&mut conn, finder, protected)?;
    Ok(RepairOutcome {
        outcome,
        backup: Some(backup),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::import::headers::FrameMeta;
    use crate::commands::import::{import_frames, ImportOptions};
    use std::path::Path;

    const TARGET: &str = "Jellyfish Nebula SHO";
    const OLD_NAME: &str =
        "Jellyfish Nebula SHO_LIGHT_SII_300.00s_2026-10-27_23-06-46_Session_2026-10-27_0051.fits";
    const NEW_NAME: &str =
        "Jellyfish Nebula SHO_LIGHT_SII_300.00s_2026-10-27_23-06-46_Session_2026-10-27A_0051.fits";
    const CAPTURED: &str = "2026-10-27T23:06:46";

    fn frame(path: &Path) -> FrameMeta {
        FrameMeta {
            path: path.to_path_buf(),
            readable: true,
            image_type: Some("LIGHT".into()),
            object: Some(TARGET.into()),
            filter: Some("SII".into()),
            timestamp: chrono::NaiveDateTime::parse_from_str(CAPTURED, "%Y-%m-%dT%H:%M:%S")
                .ok()
                .map(|at| at.and_utc().timestamp()),
            date_obs: Some(CAPTURED.into()),
            date_obs_utc: Some(CAPTURED.into()),
            exposure_s: Some(300.0),
            gain: Some(100),
            offset: Some(30),
            binning_x: Some(1),
            binning_y: Some(1),
            ra_deg: Some(94.3),
            dec_deg: Some(22.5),
            telescope: Some("EdgeHD".into()),
            camera: Some("ASI2600".into()),
            focal_length_mm: Some(1960.0),
            ..Default::default()
        }
    }

    /// A catalog file and an image folder, with one light imported from
    /// `OLD_NAME`.
    struct Catalog {
        _dir: tempfile::TempDir,
        db: PathBuf,
        images: PathBuf,
        conn: Connection,
    }

    impl Catalog {
        fn with_first_import() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("catalog.sqlite");
            let images = dir.path().join("images");
            std::fs::create_dir_all(&images).unwrap();
            let mut conn = Connection::open(&db).unwrap();
            crate::ts_schema::apply_schema(&conn).unwrap();
            std::fs::write(images.join(OLD_NAME), b"fits").unwrap();
            let outcome = import_frames(
                &mut conn,
                vec![frame(&images.join(OLD_NAME))],
                &ImportOptions::default(),
            )
            .unwrap();
            assert_eq!(outcome.imported, 1);
            Self {
                _dir: dir,
                db,
                images,
                conn,
            }
        }

        fn rename(&self) {
            std::fs::rename(self.images.join(OLD_NAME), self.images.join(NEW_NAME)).unwrap();
        }

        fn finder(&self, walked: Option<&[&str]>) -> FileFinder {
            FileFinder::in_folders(
                None,
                vec![self.images.clone()],
                walked.map(|names| names.iter().map(|name| name.to_lowercase()).collect()),
            )
        }

        fn import_new_name(
            &mut self,
            finder: Option<FileFinder>,
        ) -> crate::commands::import::ImportOutcome {
            import_frames(
                &mut self.conn,
                vec![frame(&self.images.join(NEW_NAME))],
                &ImportOptions {
                    find_files: finder,
                    ..ImportOptions::default()
                },
            )
            .unwrap()
        }

        /// (Id, guid, FileName, grade) of each light, by Id.
        fn lights(&self) -> Vec<(i64, String, String, i64)> {
            let mut statement = self
                .conn
                .prepare(
                    "SELECT Id, guid, json_extract(metadata, '$.FileName'), gradingStatus
                     FROM acquiredimage ORDER BY Id",
                )
                .unwrap();
            statement
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        }

        fn grade(&self, id: i64, grade: i64) {
            self.conn
                .execute(
                    "UPDATE acquiredimage SET gradingStatus = ?1 WHERE Id = ?2",
                    params![grade, id],
                )
                .unwrap();
        }

        /// Catalogue light `row` again under `guid`, as a merge of another
        /// catalog that holds the same frame under a guid of its own does:
        /// in a twin of its target, also under a guid of its own.
        /// `file_name` gives the copy another name.
        fn copy_light(&self, row: i64, guid: &str, file_name: Option<&str>) -> i64 {
            self.conn
                .execute_batch(&format!(
                    "CREATE TEMP TABLE twin_project AS SELECT * FROM project LIMIT 1;
                     UPDATE twin_project SET Id = NULL, guid = 'project-{guid}';
                     INSERT INTO project SELECT * FROM twin_project;
                     DROP TABLE twin_project;
                     CREATE TEMP TABLE twin_target AS SELECT * FROM target LIMIT 1;
                     UPDATE twin_target SET Id = NULL, guid = 'target-{guid}',
                         projectid = (SELECT Id FROM project WHERE guid = 'project-{guid}');
                     INSERT INTO target SELECT * FROM twin_target;
                     DROP TABLE twin_target;
                     CREATE TEMP TABLE copy AS SELECT * FROM acquiredimage WHERE Id = {row};
                     UPDATE copy SET Id = NULL, guid = '{guid}', exposureId = 0,
                         projectId = (SELECT Id FROM project WHERE guid = 'project-{guid}'),
                         targetId = (SELECT Id FROM target WHERE guid = 'target-{guid}');
                     INSERT INTO acquiredimage SELECT * FROM copy;
                     DROP TABLE copy;"
                ))
                .unwrap();
            let id = self.conn.last_insert_rowid();
            if let Some(file_name) = file_name {
                let path = self.images.join(file_name).to_string_lossy().into_owned();
                self.conn
                    .execute(
                        "UPDATE acquiredimage SET metadata = json_set(metadata, '$.FileName', ?1)
                         WHERE Id = ?2",
                        params![path, id],
                    )
                    .unwrap();
            }
            id
        }

        /// (acquired, accepted) of the light's exposure plan.
        fn plan_counts(&self) -> (i64, i64) {
            self.conn
                .query_row("SELECT acquired, accepted FROM exposureplan", [], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .unwrap()
        }

        /// The state the reported catalog was in: the renamed file was
        /// imported as a second light.
        fn with_twin() -> Self {
            let mut catalog = Self::with_first_import();
            catalog.rename();
            let outcome = catalog.import_new_name(None);
            assert_eq!(outcome.imported, 1, "without a finder, as before");
            assert_eq!(catalog.lights().len(), 2);
            catalog
        }
    }

    #[test]
    fn a_renamed_file_takes_over_the_light_its_old_name_made() {
        let mut catalog = Catalog::with_first_import();
        let [(id, guid, _, _)] = catalog.lights().try_into().unwrap();
        catalog.grade(id, 1);
        catalog.rename();

        let finder = catalog.finder(Some(&[NEW_NAME]));
        let outcome = catalog.import_new_name(Some(finder));

        assert_eq!((outcome.renamed, outcome.imported), (1, 0));
        let new_path = catalog.images.join(NEW_NAME).to_string_lossy().into_owned();
        assert_eq!(catalog.lights(), vec![(id, guid, new_path, 1)]);
    }

    #[test]
    fn a_copy_of_a_light_whose_file_is_there_imports_as_before() {
        let mut catalog = Catalog::with_first_import();
        std::fs::copy(catalog.images.join(OLD_NAME), catalog.images.join(NEW_NAME)).unwrap();

        let finder = catalog.finder(Some(&[OLD_NAME, NEW_NAME]));
        let outcome = catalog.import_new_name(Some(finder));

        assert_eq!((outcome.renamed, outcome.imported), (0, 1));
        assert_eq!(catalog.lights().len(), 2);
    }

    #[test]
    fn a_different_exposure_is_not_taken_for_a_renamed_file() {
        let mut catalog = Catalog::with_first_import();
        catalog.rename();
        let finder = catalog.finder(Some(&[NEW_NAME]));
        let mut later = frame(&catalog.images.join(NEW_NAME));
        later.date_obs_utc = Some("2026-10-27T23:12:01".into());
        later.timestamp = later.timestamp.map(|at| at + 315);

        let outcome = import_frames(
            &mut catalog.conn,
            vec![later],
            &ImportOptions {
                find_files: Some(finder),
                ..ImportOptions::default()
            },
        )
        .unwrap();

        assert_eq!((outcome.renamed, outcome.imported), (0, 1));
    }

    #[test]
    fn merge_folds_the_twin_into_the_first_light() {
        let mut catalog = Catalog::with_twin();
        let lights = catalog.lights();
        let (first, twin) = (lights[0].clone(), lights[1].clone());
        // The renamed file was graded, as it is the one with pixels.
        catalog.grade(twin.0, 1);
        crate::db::reconcile_accepted_counts(&catalog.conn).unwrap();
        assert_eq!(catalog.plan_counts(), (2, 1));
        let finder = catalog.finder(None);
        let protected = BTreeSet::new();

        let report = plan(&catalog.conn, &finder, &protected).unwrap();
        assert_eq!(report.pairs.len(), 1, "{report:?}");
        assert_eq!(
            (report.pairs[0].kept.id, report.pairs[0].twin.id),
            (first.0, twin.0)
        );
        assert!(report.pairs[0].takes_grade);

        let outcome = merge(&mut catalog.conn, &finder, &protected).unwrap();

        assert_eq!(outcome.merged.len(), 1);
        assert_eq!(
            catalog.lights(),
            vec![(first.0, first.1.clone(), twin.2.clone(), 1)]
        );
        assert_eq!(catalog.plan_counts(), (1, 1));
        // A sync that sends the first light's old name leaves the new one.
        assert_eq!(
            renamed(&catalog.conn).unwrap()[&first.1],
            Renamed {
                source_name: first.2.clone(),
                file_name: twin.2.clone(),
            }
        );
        // A pull from a catalog that still has the twin leaves it out.
        assert!(
            crate::commands::reject_removal::removed_guids(&catalog.conn)
                .unwrap()
                .contains(&twin.1)
        );
        // Nothing is left to merge.
        assert!(plan(&catalog.conn, &finder, &protected)
            .unwrap()
            .pairs
            .is_empty());
    }

    #[test]
    fn twins_with_different_grades_or_a_report_stay() {
        let catalog = Catalog::with_twin();
        let lights = catalog.lights();
        let finder = catalog.finder(None);

        catalog.grade(lights[0].0, 2);
        catalog.grade(lights[1].0, 1);
        let report = plan(&catalog.conn, &finder, &BTreeSet::new()).unwrap();
        assert!(report.pairs.is_empty());
        assert!(
            report.held[0].reason.contains("different grades"),
            "{report:?}"
        );

        catalog.grade(lights[0].0, 0);
        let protected = BTreeSet::from([lights[1].1.clone()]);
        let report = plan(&catalog.conn, &finder, &protected).unwrap();
        assert!(report.pairs.is_empty());
        assert!(
            report.held[0].reason.contains("collaboration"),
            "{report:?}"
        );
    }

    #[test]
    fn copies_of_the_first_light_fold_into_one_light_with_the_twin() {
        let mut catalog = Catalog::with_twin();
        let lights = catalog.lights();
        let (first, twin) = (lights[0].clone(), lights[1].clone());
        let copy = catalog.copy_light(first.0, "merged-copy", None);
        // The copy was graded in the catalog it came from.
        catalog.grade(copy, 1);
        let finder = catalog.finder(None);
        let protected = BTreeSet::new();

        let report = plan(&catalog.conn, &finder, &protected).unwrap();
        assert!(report.held.is_empty(), "{report:?}");
        let [pair] = report.pairs.as_slice() else {
            panic!("{report:?}");
        };
        // The first light stays, in the target the renamed file was
        // imported into, and takes the copy's grade.
        assert_eq!((pair.kept.id, pair.twin.id), (first.0, twin.0));
        assert_eq!(
            pair.copies.iter().map(|light| light.id).collect::<Vec<_>>(),
            vec![copy]
        );
        assert!(pair.takes_grade);

        let outcome = merge(&mut catalog.conn, &finder, &protected).unwrap();

        assert_eq!(outcome.merged.len(), 1);
        assert_eq!(
            catalog.lights(),
            vec![(first.0, first.1.clone(), twin.2.clone(), 1)]
        );
        let removed = crate::commands::reject_removal::removed_guids(&catalog.conn).unwrap();
        assert!(removed.contains("merged-copy") && removed.contains(&twin.1));
        let after = plan(&catalog.conn, &finder, &protected).unwrap();
        assert!(after.pairs.is_empty() && after.held.is_empty(), "{after:?}");
    }

    #[test]
    fn a_renamed_file_catalogued_twice_folds_in_too() {
        let mut catalog = Catalog::with_twin();
        let lights = catalog.lights();
        let (first, twin) = (lights[0].clone(), lights[1].clone());
        // Both catalogs imported the folder before and after the rename.
        let copy = catalog.copy_light(first.0, "merged-first", None);
        let twin_copy = catalog.copy_light(twin.0, "merged-twin", None);
        let finder = catalog.finder(None);
        let protected = BTreeSet::new();

        let report = plan(&catalog.conn, &finder, &protected).unwrap();
        assert!(report.held.is_empty(), "{report:?}");
        let [pair] = report.pairs.as_slice() else {
            panic!("{report:?}");
        };
        assert_eq!((pair.kept.id, pair.twin.id), (first.0, twin.0));
        let ids = |lights: &[Light]| lights.iter().map(|light| light.id).collect::<Vec<_>>();
        assert_eq!(
            (ids(&pair.copies), ids(&pair.twin_copies)),
            (vec![copy], vec![twin_copy])
        );

        merge(&mut catalog.conn, &finder, &protected).unwrap();

        assert_eq!(
            catalog.lights(),
            vec![(first.0, first.1.clone(), twin.2.clone(), 0)]
        );
    }

    /// Target Scheduler's record of the first light, in another profile
    /// with its own project, target (named `target_name` when given) and
    /// exposure plan, under the name before the rename. Returns its id and
    /// file name.
    fn add_target_scheduler_record(
        catalog: &Catalog,
        first: i64,
        target_name: Option<&str>,
    ) -> (i64, String) {
        let old_path = format!(r"C:\Users\astro\Documents\NINA_Images\{OLD_NAME}");
        let metadata = serde_json::json!({
            "FileName": old_path,
            "SessionId": 113,
            "FilterName": "SII",
            "ExposureStartTime": "2026-10-27T23:06:46.4882859Z",
            "ExposureDuration": 300.0,
            "Gain": 100,
            "Offset": 30,
            "DetectedStars": 687,
            "HFR": 2.44,
            "GuidingRMS": 0.48,
            "GuidingRMSArcSec": 1.65,
            "Airmass": 1.3536962022283023,
            "FocuserPosition": 5735,
        })
        .to_string();
        catalog
            .conn
            .execute_batch(
                "CREATE TEMP TABLE ts_project AS SELECT * FROM project LIMIT 1;
             UPDATE ts_project SET Id = NULL, guid = 'ts-project', profileId = 'ts-profile',
                 name = 'IC 443 Jellyfish Nebula';
             INSERT INTO project SELECT * FROM ts_project;
             DROP TABLE ts_project;
             CREATE TEMP TABLE ts_target AS SELECT * FROM target LIMIT 1;
             UPDATE ts_target SET Id = NULL, guid = 'ts-target',
                 projectid = (SELECT Id FROM project WHERE guid = 'ts-project');
             INSERT INTO target SELECT * FROM ts_target;
             DROP TABLE ts_target;
             CREATE TEMP TABLE ts_plan AS SELECT * FROM exposureplan LIMIT 1;
             UPDATE ts_plan SET Id = NULL, guid = 'ts-plan', profileId = 'ts-profile',
                 desired = 45, acquired = 1, accepted = 1,
                 targetid = (SELECT Id FROM target WHERE guid = 'ts-target');
             INSERT INTO exposureplan SELECT * FROM ts_plan;
             DROP TABLE ts_plan;",
            )
            .unwrap();
        catalog
            .conn
            .execute(
                "INSERT INTO acquiredimage (projectId, targetId, acquireddate, filtername,
                 gradingStatus, metadata, profileId, exposureId, guid)
             SELECT p.Id, t.Id, a.acquireddate, 'SII', 1, ?1, 'ts-profile', e.Id, 'ts-light'
             FROM project p, target t, exposureplan e, acquiredimage a
             WHERE p.guid = 'ts-project' AND t.guid = 'ts-target' AND e.guid = 'ts-plan'
                 AND a.Id = ?2",
                params![metadata, first],
            )
            .unwrap();
        let ts_id = catalog.conn.last_insert_rowid();
        if let Some(name) = target_name {
            catalog
                .conn
                .execute(
                    "UPDATE target SET name = ?1 WHERE guid = 'ts-target'",
                    [name],
                )
                .unwrap();
        }
        (ts_id, old_path)
    }

    #[test]
    fn target_schedulers_record_of_a_light_stays_over_an_import_of_it() {
        // Target Scheduler recorded the exposure under another profile,
        // with its own project, target and plan. An import of the capture
        // folder catalogued it again before the rename, and once more
        // after it.
        let mut catalog = Catalog::with_twin();
        let lights = catalog.lights();
        let (first, twin) = (lights[0].clone(), lights[1].clone());
        catalog.grade(twin.0, 1);
        let (ts_id, old_path) = add_target_scheduler_record(&catalog, first.0, None);
        let placed = |catalog: &Catalog| -> (String, i64, i64, i64, String) {
            catalog
                .conn
                .query_row(
                    "SELECT a.profileId, a.projectId, a.targetId, a.exposureId, p.guid
                     FROM acquiredimage a JOIN project p ON p.Id = a.projectId
                     WHERE a.guid = 'ts-light'",
                    [],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    },
                )
                .unwrap()
        };
        let counts = |catalog: &Catalog, guid: &str| -> (i64, i64) {
            catalog
                .conn
                .query_row(
                    "SELECT acquired, accepted FROM exposureplan WHERE guid = ?1",
                    [guid],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap()
        };
        let import_plan: String = catalog
            .conn
            .query_row(
                "SELECT e.guid FROM exposureplan e JOIN acquiredimage a ON a.exposureId = e.Id
                 WHERE a.Id = ?1",
                [first.0],
                |row| row.get(0),
            )
            .unwrap();
        crate::db::reconcile_accepted_counts(&catalog.conn).unwrap();
        assert_eq!(counts(&catalog, &import_plan), (2, 1));
        assert_eq!(counts(&catalog, "ts-plan"), (1, 1));
        let before = placed(&catalog);
        assert_eq!(before.4, "ts-project");
        let finder = catalog.finder(None);
        let protected = BTreeSet::new();

        let report = plan(&catalog.conn, &finder, &protected).unwrap();
        assert!(report.held.is_empty(), "{report:?}");
        let [pair] = report.pairs.as_slice() else {
            panic!("{report:?}");
        };
        // Target Scheduler's row stays, though the import's is in the
        // renamed file's target and is older.
        assert_eq!((pair.kept.id, pair.twin.id), (ts_id, twin.0));
        assert_eq!(
            pair.copies.iter().map(|light| light.id).collect::<Vec<_>>(),
            vec![first.0]
        );
        assert!(!pair.takes_grade);

        merge(&mut catalog.conn, &finder, &protected).unwrap();

        assert_eq!(
            catalog.lights(),
            vec![(ts_id, "ts-light".to_string(), twin.2.clone(), 1)]
        );
        assert_eq!(placed(&catalog), before);
        assert_eq!(counts(&catalog, "ts-plan"), (1, 1));
        assert_eq!(counts(&catalog, &import_plan), (0, 0));
        // A Target Scheduler sync sends the name it recorded; the light
        // keeps the renamed file.
        assert_eq!(
            renamed(&catalog.conn).unwrap()["ts-light"],
            Renamed {
                source_name: old_path,
                file_name: twin.2.clone(),
            }
        );
        let merged: BTreeSet<String> = catalog
            .conn
            .prepare("SELECT removed_guid FROM psf_guard_merged_light WHERE kept_guid = 'ts-light'")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(merged, BTreeSet::from([first.1, twin.1]));
    }

    /// The state issue #1100's second database shows: the target was
    /// renamed in N.I.N.A. after the import, and an earlier merge already
    /// removed the import's light under the old name. Target Scheduler's
    /// record and the renamed file's light are left, in targets with
    /// different names. The renamed file's headers gave `focuser`.
    fn renamed_target_catalog(focuser: i64) -> (Catalog, i64, String, (i64, String, String, i64)) {
        let catalog = Catalog::with_twin();
        let lights = catalog.lights();
        let (first, twin) = (lights[0].clone(), lights[1].clone());
        let (ts_id, old_path) =
            add_target_scheduler_record(&catalog, first.0, Some("IC 443 Jellyfish Nebula SHO"));
        catalog
            .conn
            .execute("DELETE FROM acquiredimage WHERE Id = ?1", [first.0])
            .unwrap();
        catalog
            .conn
            .execute(
                "UPDATE acquiredimage SET metadata = json_set(metadata,
                     '$.Airmass', 1.3536962022283, '$.FocuserPosition', ?1)
                 WHERE Id = ?2",
                params![focuser, twin.0],
            )
            .unwrap();
        crate::db::reconcile_accepted_counts(&catalog.conn).unwrap();
        (catalog, ts_id, old_path, twin)
    }

    fn plan_counts(catalog: &Catalog, guid: &str) -> (i64, i64) {
        catalog
            .conn
            .query_row(
                "SELECT acquired, accepted FROM exposureplan WHERE guid = ?1",
                [guid],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    #[test]
    fn another_rigs_frame_in_another_target_is_not_a_renamed_copy() {
        // Same second, exposure and filter, but another rig's focuser
        // position: a different frame, though Target Scheduler's file is
        // gone and the import's is present.
        let (catalog, _, _, _) = renamed_target_catalog(6120);
        let finder = catalog.finder(None);

        let report = plan(&catalog.conn, &finder, &BTreeSet::new()).unwrap();
        assert!(
            report.pairs.is_empty() && report.held.is_empty(),
            "{report:?}"
        );
    }

    #[test]
    fn an_import_relinks_target_schedulers_record_in_a_renamed_target() {
        // Only Target Scheduler's record of the frame is catalogued, and
        // its target was renamed in N.I.N.A.; the renamed file still
        // carries the old target name in OBJECT.
        let catalog = Catalog::with_first_import();
        let first = catalog.lights()[0].clone();
        let (ts_id, _) =
            add_target_scheduler_record(&catalog, first.0, Some("IC 443 Jellyfish Nebula SHO"));
        catalog
            .conn
            .execute("DELETE FROM acquiredimage WHERE Id = ?1", [first.0])
            .unwrap();
        catalog.rename();
        let finder = catalog.finder(None);
        let new_path = catalog.images.join(NEW_NAME);
        let with_readings = |focuser_position| FrameMeta {
            airmass: Some(1.35370),
            focuser_position,
            ..frame(&new_path)
        };

        // Another rig's focuser position, or no readings: not this frame.
        for other in [with_readings(Some(6120)), with_readings(None)] {
            let other = FrameMeta {
                airmass: other.focuser_position.and(other.airmass),
                ..other
            };
            assert!(relink_renamed(&catalog.conn, &[other], &finder)
                .unwrap()
                .is_empty());
        }
        let relinked =
            relink_renamed(&catalog.conn, &[with_readings(Some(5735))], &finder).unwrap();

        assert_eq!(relinked, vec![0]);
        assert_eq!(
            catalog.lights(),
            vec![(
                ts_id,
                "ts-light".to_string(),
                new_path.to_string_lossy().into_owned(),
                1
            )]
        );
    }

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

    #[test]
    fn target_schedulers_record_matches_an_import_in_a_target_renamed_since() {
        let (mut catalog, ts_id, old_path, twin) = renamed_target_catalog(5735);
        let import_plan: String = catalog
            .conn
            .query_row(
                "SELECT e.guid FROM exposureplan e JOIN acquiredimage a ON a.exposureId = e.Id
                 WHERE a.Id = ?1",
                [twin.0],
                |row| row.get(0),
            )
            .unwrap();
        let import_before = plan_counts(&catalog, &import_plan);
        let finder = catalog.finder(None);
        let protected = BTreeSet::new();

        let report = plan(&catalog.conn, &finder, &protected).unwrap();
        assert!(report.held.is_empty(), "{report:?}");
        let [pair] = report.pairs.as_slice() else {
            panic!("{report:?}");
        };
        assert_eq!((pair.kept.id, pair.twin.id), (ts_id, twin.0));
        assert!(pair.copies.is_empty());

        merge(&mut catalog.conn, &finder, &protected).unwrap();

        assert_eq!(
            catalog.lights(),
            vec![(ts_id, "ts-light".to_string(), twin.2.clone(), 1)]
        );
        assert_eq!(
            renamed(&catalog.conn).unwrap()["ts-light"],
            Renamed {
                source_name: old_path,
                file_name: twin.2.clone(),
            }
        );
        // Target Scheduler's plan keeps counting the frame; the import's
        // counts one fewer.
        assert_eq!(plan_counts(&catalog, "ts-plan"), (1, 1));
        assert_eq!(
            plan_counts(&catalog, &import_plan),
            (import_before.0 - 1, import_before.1)
        );
    }

    #[test]
    fn two_imports_in_differently_named_targets_still_differ() {
        // Between two lights an import made, the target's name still
        // counts: neither is Target Scheduler's record.
        let catalog = Catalog::with_twin();
        let lights = catalog.lights();
        catalog
            .conn
            .execute_batch(
                "CREATE TEMP TABLE other_target AS SELECT * FROM target LIMIT 1;
                 UPDATE other_target SET Id = NULL, guid = 'other-target', name = 'Another target';
                 INSERT INTO target SELECT * FROM other_target;
                 DROP TABLE other_target;",
            )
            .unwrap();
        catalog
            .conn
            .execute(
                "UPDATE acquiredimage SET targetId = (SELECT Id FROM target WHERE guid = 'other-target')
                 WHERE Id = ?1",
                [lights[1].0],
            )
            .unwrap();
        let finder = catalog.finder(None);

        let report = plan(&catalog.conn, &finder, &BTreeSet::new()).unwrap();
        assert!(
            report.pairs.is_empty() && report.held.is_empty(),
            "{report:?}"
        );
    }

    #[test]
    fn a_copy_that_must_stay_is_the_light_kept() {
        let mut catalog = Catalog::with_twin();
        let lights = catalog.lights();
        let (first, twin) = (lights[0].clone(), lights[1].clone());
        let copy = catalog.copy_light(first.0, "reported-copy", None);
        let finder = catalog.finder(None);
        let protected = BTreeSet::from(["reported-copy".to_string()]);

        let report = plan(&catalog.conn, &finder, &protected).unwrap();
        let [pair] = report.pairs.as_slice() else {
            panic!("{report:?}");
        };
        assert_eq!(
            (pair.kept.id, pair.copies[0].id),
            (copy, first.0),
            "{report:?}"
        );

        merge(&mut catalog.conn, &finder, &protected).unwrap();
        assert_eq!(
            catalog.lights(),
            vec![(copy, "reported-copy".to_string(), twin.2.clone(), 0)]
        );
    }

    #[test]
    fn missing_lights_of_other_names_or_grades_stay() {
        let catalog = Catalog::with_twin();
        let lights = catalog.lights();
        let finder = catalog.finder(None);
        let reasons = || {
            let report = plan(&catalog.conn, &finder, &BTreeSet::new()).unwrap();
            assert!(report.pairs.is_empty(), "{report:?}");
            report
                .held
                .into_iter()
                .map(|held| held.reason)
                .collect::<Vec<_>>()
        };
        let remove = |id: i64| {
            catalog
                .conn
                .execute("DELETE FROM acquiredimage WHERE Id = ?1", [id])
                .unwrap();
        };

        // A missing light of another name is the same exposure: which of
        // the two the renamed file is cannot be told.
        let other = catalog.copy_light(
            lights[0].0,
            "other-name",
            Some("Jellyfish Nebula SHO_LIGHT_SII_300.00s_2026-10-27_23-06-46_0051.fits"),
        );
        let held = reasons();
        assert!(
            !held.is_empty()
                && held
                    .iter()
                    .all(|reason| reason.contains("under another name")),
            "{held:?}"
        );
        remove(other);

        // A copy under the first light's name that matches the renamed
        // file but not the first light (their exposures differ by just
        // under twice the tolerance): not a copy of the first light.
        let set_exposure = |id: i64, seconds: f64| {
            catalog
                .conn
                .execute(
                    "UPDATE acquiredimage SET metadata =
                         json_set(metadata, '$.ExposureDuration', ?1) WHERE Id = ?2",
                    params![seconds, id],
                )
                .unwrap();
        };
        let drifted = catalog.copy_light(lights[0].0, "drifted", None);
        set_exposure(lights[1].0, 300.0008);
        set_exposure(drifted, 300.0016);
        // Each of the two missing lights is listed, since neither is a
        // copy of the other.
        let held = reasons();
        assert!(
            held.len() == 2
                && held
                    .iter()
                    .all(|reason| reason == "it matches lights that are not copies of one another"),
            "{held:?}"
        );
        remove(drifted);
        set_exposure(lights[1].0, 300.0);

        // Copies graded differently stay until someone grades them alike,
        // and are listed once.
        let copy = catalog.copy_light(lights[0].0, "graded-copy", None);
        catalog.grade(copy, 2);
        catalog.grade(lights[0].0, 1);
        let held = reasons();
        assert_eq!(held.len(), 1, "{held:?}");
        assert!(held[0].contains("grade them to match"), "{held:?}");
    }

    #[test]
    fn twins_stay_while_both_files_are_there() {
        let catalog = Catalog::with_twin();
        std::fs::write(catalog.images.join(OLD_NAME), b"fits").unwrap();

        let report = plan(&catalog.conn, &catalog.finder(None), &BTreeSet::new()).unwrap();

        assert!(
            report.pairs.is_empty() && report.held.is_empty(),
            "{report:?}"
        );
    }

    fn pull(source: &Connection, catalog: &Connection) -> crate::commands::sync::PullSummary {
        crate::commands::sync::sync_pull(
            source,
            catalog,
            &crate::commands::sync::PullOptions {
                dry_run: false,
                with_image_data: false,
                project_filter: None,
                deletions: Default::default(),
            },
        )
        .unwrap()
    }

    /// The catalog's light as a sync's source would send it: renamed here
    /// after the copy is taken.
    fn relinked_with_source() -> (Catalog, Connection, String) {
        let mut catalog = Catalog::with_first_import();
        let copy = catalog.db.with_file_name("source.sqlite");
        catalog
            .conn
            .execute("VACUUM INTO ?1", [copy.to_string_lossy()])
            .unwrap();
        catalog.rename();
        let finder = catalog.finder(Some(&[NEW_NAME]));
        assert_eq!(catalog.import_new_name(Some(finder)).renamed, 1);
        let new_path = catalog.images.join(NEW_NAME).to_string_lossy().into_owned();
        (catalog, Connection::open(copy).unwrap(), new_path)
    }

    #[test]
    fn a_sync_that_sends_the_old_name_leaves_the_new_one() {
        let (mut catalog, source, new_path) = relinked_with_source();
        let [(_, guid, _, _)] = catalog.lights().try_into().unwrap();
        let old_path = catalog.images.join(OLD_NAME).to_string_lossy().into_owned();
        assert_eq!(
            renamed(&catalog.conn).unwrap(),
            HashMap::from([(
                guid.clone(),
                Renamed {
                    source_name: old_path.clone(),
                    file_name: new_path.clone(),
                }
            )])
        );

        // A rig's sync: nothing else changed, so nothing is written.
        let summary = pull(&source, &catalog.conn);
        assert_eq!(
            (
                summary.acquiredimage.unchanged,
                summary.acquiredimage.updated
            ),
            (1, 0)
        );
        assert_eq!(catalog.lights()[0].2, new_path);

        // A Target Scheduler sync.
        let tx = catalog.conn.transaction().unwrap();
        crate::commands::sync::sync_arrivals(&source, &tx, &HashSet::new(), &Default::default())
            .unwrap();
        tx.commit().unwrap();
        assert_eq!(catalog.lights()[0].2, new_path);

        // A peer that pulls this catalog gets the name its own copy has.
        let bundle = crate::server::remote_sync::export_bundle(
            &catalog.db,
            "catalog",
            crate::server::remote_sync::SyncOperation::Merge,
            false,
            false,
            Default::default(),
        )
        .unwrap();
        let table = &bundle.tables["acquiredimage"];
        let metadata = table
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case("metadata"))
            .unwrap();
        let sent = table.rows[0].values[metadata].value.as_deref().unwrap();
        assert_eq!(file_name_in(sent).as_deref(), Some(old_path.as_str()));
    }

    #[test]
    fn a_name_the_source_gives_the_file_itself_stands() {
        let (catalog, source, _) = relinked_with_source();
        let theirs = r"C:\Users\nina\Images\Jellyfish_SII_0051_final.fits";
        source
            .execute(
                "UPDATE acquiredimage SET metadata = json_set(metadata, '$.FileName', ?1)",
                [theirs],
            )
            .unwrap();

        pull(&source, &catalog.conn);

        assert_eq!(catalog.lights()[0].2, theirs);
        assert!(renamed(&catalog.conn).unwrap().is_empty());
    }

    #[test]
    fn a_light_renamed_twice_keeps_the_name_its_source_knows() {
        let (mut catalog, source, _) = relinked_with_source();
        const NEWEST: &str =
            "Jellyfish Nebula SHO_LIGHT_SII_300.00s_2026-10-27_23-06-46_Session_2026-10-27C_0051.fits";
        std::fs::rename(catalog.images.join(NEW_NAME), catalog.images.join(NEWEST)).unwrap();
        let finder = catalog.finder(Some(&[NEWEST]));
        let outcome = import_frames(
            &mut catalog.conn,
            vec![frame(&catalog.images.join(NEWEST))],
            &ImportOptions {
                find_files: Some(finder),
                ..ImportOptions::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.renamed, 1);

        pull(&source, &catalog.conn);

        let newest = catalog.images.join(NEWEST).to_string_lossy().into_owned();
        assert_eq!(catalog.lights()[0].2, newest);
        let [(_, record)] = renamed(&catalog.conn)
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        assert!(record.source_name.ends_with(OLD_NAME), "{record:?}");
    }

    #[test]
    fn the_repair_copies_the_database_first_and_only_when_it_merges() {
        let catalog = Catalog::with_twin();
        let finder = catalog.finder(None);
        let backups = |catalog: &Catalog| {
            std::fs::read_dir(catalog.db.parent().unwrap())
                .unwrap()
                .filter_map(|entry| entry.ok())
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .contains(".before-renamed-merge-")
                })
                .count()
        };

        let repaired = repair_database(&catalog.db, &finder, &BTreeSet::new()).unwrap();
        assert_eq!(repaired.outcome.merged.len(), 1);
        assert!(repaired.backup.is_some());
        assert_eq!(backups(&catalog), 1);
        // The copy holds both lights, as they were.
        let copy = Connection::open(repaired.backup.unwrap()).unwrap();
        let rows: i64 = copy
            .query_row("SELECT count(*) FROM acquiredimage", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 2);

        let again = repair_database(&catalog.db, &finder, &BTreeSet::new()).unwrap();
        assert!(again.outcome.merged.is_empty() && again.backup.is_none());
        assert_eq!(backups(&catalog), 1);
    }
}
