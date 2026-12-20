//! Project-local exposure families shared by the image grid and stack builders.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use psf_guard_api::error::AppError;

const SETTINGS_TABLE: &str = "psf_guard_project_processing";
const EXPOSURE_SPLIT_RATIO: f64 = 2.0;
/// Frames of different integration times are stacked apart unless a project
/// says otherwise: normalization cannot give a 120 s frame the signal of a
/// 300 s one, so mixing them dims the stack.
const SPLIT_EXPOSURE_GROUPS_DEFAULT: bool = true;

type ExposureStream = Vec<(psf_stacking::ids::ImageId, Option<f64>)>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct ProjectProcessingSettings {
    pub split_exposure_groups: bool,
    /// The folder below the database's process directory this project's
    /// masters are saved to, as last used. Absent until a save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub process_folder: Option<String>,
}

impl Default for ProjectProcessingSettings {
    fn default() -> Self {
        Self {
            split_exposure_groups: SPLIT_EXPOSURE_GROUPS_DEFAULT,
            process_folder: None,
        }
    }
}

/// Whether the settings table already carries `column`; a table made by an
/// earlier build lacks the later ones.
fn has_column(conn: &Connection, column: &str) -> Result<bool, AppError> {
    let mut statement = conn
        .prepare("PRAGMA table_info(psf_guard_project_processing)")
        .map_err(AppError::db)?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(AppError::db)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(AppError::db)?;
    Ok(columns.iter().any(|name| name == column))
}

/// Create the settings table and bring an older one up to date.
///
/// `split_chosen` records that a person set the grouping. Rows without it
/// (made only to remember a process folder, or by a build whose default was
/// off) follow [`SPLIT_EXPOSURE_GROUPS_DEFAULT`].
fn ensure_settings_table(conn: &Connection) -> Result<(), AppError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS psf_guard_project_processing (
            project_key TEXT PRIMARY KEY,
            split_exposure_groups INTEGER NOT NULL CHECK(split_exposure_groups IN (0,1))
        )",
    )
    .map_err(AppError::db)?;
    for (column, definition) in [("process_folder", "TEXT"), ("split_chosen", "INTEGER")] {
        if !has_column(conn, column)? {
            conn.execute_batch(&format!(
                "ALTER TABLE psf_guard_project_processing ADD COLUMN {column} {definition}"
            ))
            .map_err(AppError::db)?;
        }
    }
    Ok(())
}

/// Remember the folder a project's masters were saved to, without touching
/// its other settings.
pub fn remember_process_folder(
    conn: &mut Connection,
    project_id: psf_stacking::ids::ProjectId,
    folder: &str,
) -> Result<(), AppError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(AppError::db)?;
    let key = project_key(&tx, project_id)?;
    ensure_settings_table(&tx)?;
    // The folder is not a grouping choice: a new row leaves `split_chosen`
    // empty so the project keeps following the default.
    tx.execute(
        "INSERT INTO psf_guard_project_processing(project_key,split_exposure_groups,process_folder)
         VALUES (?1,?2,?3) ON CONFLICT(project_key) DO UPDATE
         SET process_folder=excluded.process_folder",
        params![key, SPLIT_EXPOSURE_GROUPS_DEFAULT, folder],
    )
    .map_err(AppError::db)?;
    tx.commit().map_err(AppError::db)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct ExposureGroup {
    pub key: String,
    pub label: String,
    pub min_seconds: Option<f64>,
    pub max_seconds: Option<f64>,
}

/// The key a channel's stack made on a comet carries in place of its
/// exposure group's: `comet` alone, or after the group's own key. A comet
/// target's frames stack twice, on the stars and on the comet, and this key
/// keeps the two stacks apart wherever a channel is told by its target,
/// filter and exposure group: checkpoints, claims, processing and colour
/// sources.
const COMET_KEY: &str = "comet";

impl ExposureGroup {
    /// The group a stack made on a comet is listed under. `base` is the
    /// frames' own exposure group, and `split` says whether the project
    /// stacks each exposure group apart: only then does the base key enter
    /// the comet stack's key, so the comet stack's key matches its star
    /// stack's key with the comet key added.
    pub fn on_the_comet(base: Option<&ExposureGroup>, split: bool) -> Self {
        match base {
            Some(base) => Self {
                key: if split {
                    format!("{}|{COMET_KEY}", base.key)
                } else {
                    COMET_KEY.into()
                },
                label: format!("{} · on the comet", base.label),
                ..base.clone()
            },
            None => Self {
                key: COMET_KEY.into(),
                label: "On the comet".into(),
                min_seconds: None,
                max_seconds: None,
            },
        }
    }
}

/// The exposure group's own key under a comet stack's key: `Some(None)`
/// for `comet`, `Some(Some(key))` for `key|comet`, and `None` for a key
/// that is not a comet stack's.
pub fn comet_base_key(key: &str) -> Option<Option<&str>> {
    if key == COMET_KEY {
        return Some(None);
    }
    key.strip_suffix(COMET_KEY)
        .and_then(|rest| rest.strip_suffix('|'))
        .map(Some)
}

pub struct ProjectExposureGroups {
    pub settings: ProjectProcessingSettings,
    pub by_image: HashMap<psf_stacking::ids::ImageId, ExposureGroup>,
}

/// A catalog's state as SQLite counts writes: any commit, on this connection
/// or another, changes it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CatalogRevision {
    data_version: i64,
    total_changes: u64,
}

impl CatalogRevision {
    pub fn read(conn: &Connection) -> Result<Self, AppError> {
        Ok(Self {
            data_version: conn
                .query_row("PRAGMA data_version", [], |row| row.get(0))
                .map_err(AppError::db)?,
            total_changes: conn.total_changes(),
        })
    }
}

#[derive(Default)]
pub struct ProjectExposureGroupsCache {
    entries: HashMap<
        (psf_stacking::ids::ProjectId, bool),
        (CatalogRevision, Arc<ProjectExposureGroups>),
    >,
    /// Where the catalog's nights split
    /// ([`cached_night_boundary`]), as of a revision.
    pub night_boundary: Option<(CatalogRevision, i64)>,
    /// Where each profile's lights split, by a view's override, as of a
    /// revision and the settings' digest
    /// ([`cached_light_nights`]).
    pub light_nights: HashMap<
        Option<psf_stacking::calibration::LightNightSplit>,
        (
            CatalogRevision,
            Option<String>,
            Arc<psf_stacking::calibration::LightNights>,
        ),
    >,
}

impl ProjectExposureGroupsCache {
    /// A connection reopen starts a new data-version namespace. The caller
    /// holds the connection mutex while clearing, before another read can run.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.night_boundary = None;
        self.light_nights.clear();
    }
}

/// The caller already owns the catalog's connection mutex. Always take it
/// before the cache mutex, including during connection replacement.
pub fn cached_project_groups(
    cache: &Mutex<ProjectExposureGroupsCache>,
    conn: &Connection,
    project_id: psf_stacking::ids::ProjectId,
) -> Result<Arc<ProjectExposureGroups>, AppError> {
    cached_groups(cache, conn, project_id, false)
}

pub fn cached_groups(
    cache: &Mutex<ProjectExposureGroupsCache>,
    conn: &Connection,
    project_id: psf_stacking::ids::ProjectId,
    mosaic: bool,
) -> Result<Arc<ProjectExposureGroups>, AppError> {
    let key = (project_id, mosaic);
    let revision = CatalogRevision::read(conn)?;
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached_revision, groups)) = cache.entries.get(&key)
        && *cached_revision == revision
    {
        return Ok(Arc::clone(groups));
    }
    let groups = Arc::new(load_groups(conn, project_id, mosaic)?);
    // A second connection may commit while the two read queries run. Do not
    // retain that raced result under a revision which never described it.
    if CatalogRevision::read(conn)? == revision {
        cache.entries.insert(key, (revision, Arc::clone(&groups)));
    } else {
        cache.entries.remove(&key);
    }
    Ok(groups)
}

fn project_key(
    conn: &Connection,
    project_id: psf_stacking::ids::ProjectId,
) -> Result<String, AppError> {
    let mut statement = conn
        .prepare("PRAGMA table_info(project)")
        .map_err(AppError::db)?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(AppError::db)?;
    let has_guid = columns
        .collect::<Result<Vec<_>, _>>()
        .map_err(AppError::db)?
        .iter()
        .any(|name| name.eq_ignore_ascii_case("guid"));
    let sql = if has_guid {
        "SELECT guid FROM project WHERE Id=?1"
    } else {
        "SELECT NULL FROM project WHERE Id=?1"
    };
    let guid: Option<String> = conn
        .query_row(sql, [project_id], |row| row.get(0))
        .optional()
        .map_err(AppError::db)?
        .ok_or(AppError::NotFound)?;
    if let Some(guid) = guid
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM project WHERE lower(trim(guid))=lower(?1)",
                [guid],
                |row| row.get(0),
            )
            .map_err(AppError::db)?;
        if count == 1 {
            Ok(format!("guid:{}", guid.to_ascii_lowercase()))
        } else {
            // Corrupt duplicate GUIDs must not couple two projects' settings.
            Ok(format!("local-id:{project_id}"))
        }
    } else {
        // Legacy catalogs without GUIDs retain explicitly local settings.
        Ok(format!("local-id:{project_id}"))
    }
}

/// Give a new project the processing settings of the project it was copied
/// from: exposure grouping and process folder. Nothing happens when the
/// source project has none stored.
pub fn copy_project_settings(
    conn: &Connection,
    from_project: psf_stacking::ids::ProjectId,
    to_project: psf_stacking::ids::ProjectId,
) -> Result<(), AppError> {
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [SETTINGS_TABLE],
            |row| row.get(0),
        )
        .map_err(AppError::db)?;
    if !exists {
        return Ok(());
    }
    let from_key = project_key(conn, from_project)?;
    let to_key = project_key(conn, to_project)?;
    let mut statement = conn
        .prepare("PRAGMA table_info(psf_guard_project_processing)")
        .map_err(AppError::db)?;
    let others = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(AppError::db)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(AppError::db)?
        .into_iter()
        .filter(|column| column != "project_key")
        .map(|column| format!("\"{}\"", column.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute(
        &format!(
            "INSERT OR REPLACE INTO psf_guard_project_processing (project_key, {others})
             SELECT ?2, {others} FROM psf_guard_project_processing WHERE project_key = ?1"
        ),
        params![from_key, to_key],
    )
    .map_err(AppError::db)?;
    Ok(())
}

pub fn load_settings(
    conn: &Connection,
    project_id: psf_stacking::ids::ProjectId,
) -> Result<ProjectProcessingSettings, AppError> {
    let key = project_key(conn, project_id)?;
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [SETTINGS_TABLE],
            |row| row.get(0),
        )
        .map_err(AppError::db)?;
    if !exists {
        return Ok(ProjectProcessingSettings::default());
    }
    let folder = if has_column(conn, "process_folder")? {
        "process_folder"
    } else {
        "NULL"
    };
    let chosen = if has_column(conn, "split_chosen")? {
        "split_chosen"
    } else {
        "NULL"
    };
    let sql = format!(
        "SELECT split_exposure_groups, {folder}, {chosen} \
         FROM psf_guard_project_processing WHERE project_key=?1"
    );
    let row = conn
        .query_row(&sql, [key], |row| {
            Ok((
                row.get::<_, bool>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<bool>>(2)?,
            ))
        })
        .optional()
        .map_err(AppError::db)?;
    let (split_exposure_groups, process_folder) = match row {
        Some((split, folder, Some(true))) => (split, folder),
        Some((_, folder, _)) => (SPLIT_EXPOSURE_GROUPS_DEFAULT, folder),
        None => (SPLIT_EXPOSURE_GROUPS_DEFAULT, None),
    };
    Ok(ProjectProcessingSettings {
        split_exposure_groups,
        process_folder: process_folder.filter(|folder| !folder.trim().is_empty()),
    })
}

/// Record a person's grouping choice, with the folder alongside.
pub fn save_settings(
    conn: &mut Connection,
    project_id: psf_stacking::ids::ProjectId,
    settings: ProjectProcessingSettings,
) -> Result<(), AppError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(AppError::db)?;
    let key = project_key(&tx, project_id)?;
    ensure_settings_table(&tx)?;
    tx.execute(
        "INSERT INTO psf_guard_project_processing
            (project_key,split_exposure_groups,process_folder,split_chosen)
         VALUES (?1,?2,?3,1) ON CONFLICT(project_key) DO UPDATE
         SET split_exposure_groups=excluded.split_exposure_groups,
             process_folder=excluded.process_folder,
             split_chosen=1",
        params![key, settings.split_exposure_groups, settings.process_folder],
    )
    .map_err(AppError::db)?;
    tx.commit().map_err(AppError::db)
}

pub fn exposure_seconds_from_metadata(metadata_json: &str) -> Option<f64> {
    let metadata: serde_json::Value = serde_json::from_str(metadata_json).ok()?;
    ["ExposureDuration", "ExposureTime", "EXPTIME"]
        .iter()
        .find_map(|key| {
            let value = &metadata[key];
            value
                .as_f64()
                .or_else(|| value.as_str()?.trim().parse().ok())
                .filter(|value| value.is_finite() && *value > 0.0)
        })
}

fn seconds_label(seconds: f64) -> String {
    if seconds < 0.001 {
        return format!("{seconds} s");
    }
    let value = format!("{seconds:.3}");
    format!("{} s", value.trim_end_matches('0').trim_end_matches('.'))
}

fn assign_stream(
    values: &mut [(psf_stacking::ids::ImageId, Option<f64>)],
    result: &mut HashMap<psf_stacking::ids::ImageId, ExposureGroup>,
) {
    values.sort_by(|a, b| {
        a.1.unwrap_or(0.0)
            .total_cmp(&b.1.unwrap_or(0.0))
            .then(a.0.cmp(&b.0))
    });
    let mut start = 0;
    while start < values.len() {
        let minimum = values[start].1;
        let mut end = start + 1;
        // Bound the complete family, not adjacent gaps: intermediate exposures
        // must not bridge short and long integrations into one family.
        while end < values.len()
            && match (minimum, values[end].1) {
                (Some(min), Some(value)) => value / min < EXPOSURE_SPLIT_RATIO,
                (None, None) => true,
                _ => false,
            }
        {
            end += 1;
        }
        let maximum = values[end - 1].1;
        // A newly arrived frame with slightly less exposure must not rename
        // an existing family and discard its resumable integration history.
        let anchor_id = values[start..end].iter().map(|(id, _)| *id).min().unwrap();
        let (key, label) = match (minimum, maximum) {
            (Some(min), Some(max)) => (
                format!("exposure-{anchor_id}"),
                if min == max {
                    seconds_label(min)
                } else {
                    format!("{} - {}", seconds_label(min), seconds_label(max))
                },
            ),
            _ => ("unknown".into(), "Unknown exposure".into()),
        };
        let group = ExposureGroup {
            key,
            label,
            min_seconds: minimum,
            max_seconds: maximum,
        };
        for (id, _) in &values[start..end] {
            result.insert(*id, group.clone());
        }
        start = end;
    }
}

/// Resolve against the full catalog population, before status/date/selection
/// filters. A one-channel rebuild therefore cannot change a frame's identity.
pub fn load_project_groups(
    conn: &Connection,
    project_id: psf_stacking::ids::ProjectId,
) -> Result<ProjectExposureGroups, AppError> {
    load_groups(conn, project_id, false)
}

fn load_groups(
    conn: &Connection,
    project_id: psf_stacking::ids::ProjectId,
    mosaic: bool,
) -> Result<ProjectExposureGroups, AppError> {
    let settings = load_settings(conn, project_id)?;
    let mut by_image = HashMap::new();
    // A catalog with no image table yet has nothing to group.
    let has_images: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='acquiredimage')",
            [],
            |row| row.get(0),
        )
        .map_err(AppError::db)?;
    if settings.split_exposure_groups && has_images {
        let mut statement = conn.prepare(
            "SELECT Id,targetid,COALESCE(filtername,''),metadata FROM acquiredimage WHERE projectid=?1",
        ).map_err(AppError::db)?;
        let rows = statement
            .query_map([project_id], |row| {
                Ok((
                    row.get::<_, psf_stacking::ids::ImageId>(0)?,
                    row.get::<_, psf_stacking::ids::TargetId>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(AppError::db)?;
        let mut streams: BTreeMap<(psf_stacking::ids::StackTarget, String), ExposureStream> =
            BTreeMap::new();
        for row in rows {
            let (id, target, filter, metadata) = row.map_err(AppError::db)?;
            streams
                .entry((
                    psf_stacking::ids::StackTarget::new(project_id, target, mosaic),
                    filter,
                ))
                .or_default()
                .push((
                    id,
                    metadata.as_deref().and_then(exposure_seconds_from_metadata),
                ));
        }
        for stream in streams.values_mut() {
            assign_stream(stream, &mut by_image);
        }
    }
    Ok(ProjectExposureGroups { settings, by_image })
}

/// [`catalog_night_boundary`](psf_stacking::hosted::catalog_night_boundary), kept until the catalog next changes, so the
/// stats the Library and Images read for every catalog do not scan each
/// capture time on the shared connection. Any write, such as a new frame,
/// recomputes it; noon UTC when the lights cannot be read.
///
/// The caller holds the catalog's connection mutex, as for
/// [`cached_project_groups`].
pub fn cached_night_boundary(
    cache: &Mutex<ProjectExposureGroupsCache>,
    conn: &rusqlite::Connection,
) -> Result<i64, psf_guard_api::error::AppError> {
    let revision = CatalogRevision::read(conn)?;
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached, boundary)) = cache.night_boundary
        && cached == revision
    {
        return Ok(boundary);
    }
    let boundary = psf_stacking::hosted::catalog_night_boundary(conn).unwrap_or(12 * 3_600);
    cache.night_boundary =
        (CatalogRevision::read(conn)? == revision).then_some((revision, boundary));
    Ok(boundary)
}

/// Where each profile's lights split ([`psf_stacking::calibration::LightNights`])
/// for a view's override, kept until the catalog or the settings change,
/// so the image list does not read the rig tables on every request. The
/// caller holds the catalog's connection mutex, as for
/// [`cached_night_boundary`].
pub fn cached_light_nights(
    cache: &Mutex<ProjectExposureGroupsCache>,
    conn: &rusqlite::Connection,
    view: Option<psf_stacking::calibration::LightNightSplit>,
) -> Result<std::sync::Arc<psf_stacking::calibration::LightNights>, psf_guard_api::error::AppError>
{
    let revision = CatalogRevision::read(conn)?;
    let rules = psf_stacking::calibration::rule_book().digest();
    {
        let entries = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((cached, cached_rules, nights)) = entries.light_nights.get(&view)
            && *cached == revision
            && *cached_rules == rules
        {
            return Ok(std::sync::Arc::clone(nights));
        }
    }
    let catalog = cached_night_boundary(cache, conn)?;
    let nights = std::sync::Arc::new(psf_stacking::calibration::LightNights::load_with_catalog(
        conn, catalog, view,
    ));
    if CatalogRevision::read(conn)? == revision {
        cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .light_nights
            .insert(view, (revision, rules, std::sync::Arc::clone(&nights)));
    }
    Ok(nights)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A person's choice to stack every exposure together.
    fn unsplit() -> ProjectProcessingSettings {
        ProjectProcessingSettings {
            split_exposure_groups: false,
            process_folder: None,
        }
    }

    #[test]
    fn a_comet_stack_key_adds_the_comet_to_its_star_stack_key() {
        let base = ExposureGroup {
            key: "exposure-71".into(),
            label: "30 s".into(),
            min_seconds: Some(30.0),
            max_seconds: Some(30.0),
        };
        // A project that stacks every exposure together keys its star
        // stack without the exposure group, so the comet stack does too.
        let together = ExposureGroup::on_the_comet(Some(&base), false);
        assert_eq!(together.key, "comet");
        assert_eq!(together.label, "30 s · on the comet");
        assert_eq!(comet_base_key(&together.key), Some(None));

        let apart = ExposureGroup::on_the_comet(Some(&base), true);
        assert_eq!(apart.key, "exposure-71|comet");
        assert_eq!(comet_base_key(&apart.key), Some(Some("exposure-71")));

        assert_eq!(ExposureGroup::on_the_comet(None, false).key, "comet");
        assert_eq!(comet_base_key("exposure-71"), None);
    }

    #[test]
    fn a_choice_sticks_and_an_unchosen_row_follows_the_default() {
        let mut conn = fixture();
        // A row an earlier build wrote while remembering a folder: off, but
        // nobody chose that.
        conn.execute_batch(
            "CREATE TABLE psf_guard_project_processing (
                project_key TEXT PRIMARY KEY,
                split_exposure_groups INTEGER NOT NULL CHECK(split_exposure_groups IN (0,1)),
                process_folder TEXT);
             INSERT INTO psf_guard_project_processing VALUES ('guid:project-one', 0, 'iris');",
        )
        .unwrap();
        let before = load_settings(&conn, psf_stacking::ids::ProjectId(1)).unwrap();
        assert!(before.split_exposure_groups);
        assert_eq!(before.process_folder.as_deref(), Some("iris"));

        save_settings(&mut conn, psf_stacking::ids::ProjectId(1), unsplit()).unwrap();
        assert!(
            !load_settings(&conn, psf_stacking::ids::ProjectId(1))
                .unwrap()
                .split_exposure_groups
        );
        // Remembering a folder later does not undo the choice.
        remember_process_folder(&mut conn, psf_stacking::ids::ProjectId(1), "iris-v2").unwrap();
        let after = load_settings(&conn, psf_stacking::ids::ProjectId(1)).unwrap();
        assert!(!after.split_exposure_groups);
        assert_eq!(after.process_folder.as_deref(), Some("iris-v2"));
    }

    fn fixture() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE project(Id INTEGER PRIMARY KEY,guid TEXT);
            INSERT INTO project VALUES(1,'project-one'),(2,'project-two');
            CREATE TABLE acquiredimage(Id INTEGER PRIMARY KEY,projectid INTEGER,targetid INTEGER,filtername TEXT,metadata TEXT);
            INSERT INTO acquiredimage VALUES
            (1,1,10,'R','{\"ExposureDuration\":10}'),
            (2,1,10,'R','{\"ExposureDuration\":10.01}'),
            (3,1,10,'R','{\"ExposureDuration\":19}'),
            (4,1,10,'R','{\"ExposureDuration\":30}'),
            (5,1,10,'R','{\"ExposureDuration\":300}'),
            (6,1,10,'R','{\"ExposureDuration\":0}'),
            (7,1,10,'R','bad-json'),
            (8,1,11,'R','{\"ExposureDuration\":12}'),
            (9,1,10,'G','{\"ExposureDuration\":12}'),
            (10,2,20,'R','{\"ExposureDuration\":10}');").unwrap();
        conn
    }

    #[test]
    fn mosaic_exposure_families_span_panels_without_changing_panel_groups() {
        let conn = fixture();
        let panels = load_groups(&conn, psf_stacking::ids::ProjectId(1), false).unwrap();
        let mosaic = load_groups(&conn, psf_stacking::ids::ProjectId(1), true).unwrap();
        assert_ne!(
            panels.by_image[&psf_stacking::ids::ImageId(1)].key,
            panels.by_image[&psf_stacking::ids::ImageId(8)].key
        );
        assert_eq!(
            mosaic.by_image[&psf_stacking::ids::ImageId(1)].key,
            mosaic.by_image[&psf_stacking::ids::ImageId(8)].key
        );
        assert_ne!(
            mosaic.by_image[&psf_stacking::ids::ImageId(1)].key,
            mosaic.by_image[&psf_stacking::ids::ImageId(5)].key
        );
        assert_ne!(
            mosaic.by_image[&psf_stacking::ids::ImageId(1)].key,
            mosaic.by_image[&psf_stacking::ids::ImageId(9)].key
        );
        assert_eq!(
            mosaic.by_image[&psf_stacking::ids::ImageId(1)].min_seconds,
            Some(10.0)
        );
        assert_eq!(
            load_groups(&conn, psf_stacking::ids::ProjectId(1), false)
                .unwrap()
                .by_image,
            panels.by_image
        );
    }

    #[test]
    fn an_older_settings_table_gains_the_folder_column_on_save() {
        let mut conn = fixture();
        conn.execute_batch(
            "CREATE TABLE psf_guard_project_processing (
                project_key TEXT PRIMARY KEY,
                split_exposure_groups INTEGER NOT NULL CHECK(split_exposure_groups IN (0,1)));
             INSERT INTO psf_guard_project_processing VALUES ('guid:project-one', 1);",
        )
        .unwrap();
        let before = load_settings(&conn, psf_stacking::ids::ProjectId(1)).unwrap();
        assert!(before.split_exposure_groups);
        assert_eq!(before.process_folder, None);
        remember_process_folder(&mut conn, psf_stacking::ids::ProjectId(1), "2026-iris-v1")
            .unwrap();
        let after = load_settings(&conn, psf_stacking::ids::ProjectId(1)).unwrap();
        assert!(after.split_exposure_groups);
        assert_eq!(after.process_folder.as_deref(), Some("2026-iris-v1"));
        // Project two never had a row; the folder alone makes one, and it
        // keeps following the default rather than recording a choice.
        remember_process_folder(&mut conn, psf_stacking::ids::ProjectId(2), "2026-m31").unwrap();
        let other = load_settings(&conn, psf_stacking::ids::ProjectId(2)).unwrap();
        assert!(other.split_exposure_groups);
        assert_eq!(other.process_folder.as_deref(), Some("2026-m31"));
    }

    #[test]
    fn reads_default_on_without_writing_schema() {
        let conn = fixture();
        let groups = load_project_groups(&conn, psf_stacking::ids::ProjectId(1)).unwrap();
        assert!(groups.settings.split_exposure_groups);
        assert!(!groups.by_image.is_empty());
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name=?1",
                [SETTINGS_TABLE],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
        assert!(matches!(
            load_settings(&conn, psf_stacking::ids::ProjectId(999)),
            Err(AppError::NotFound)
        ));
    }

    #[test]
    fn cached_groups_reuse_maps_and_refresh_after_local_changes() {
        let cache = Mutex::default();
        let mut conn = fixture();
        let disabled =
            cached_project_groups(&cache, &conn, psf_stacking::ids::ProjectId(1)).unwrap();
        assert!(Arc::ptr_eq(
            &disabled,
            &cached_project_groups(&cache, &conn, psf_stacking::ids::ProjectId(1)).unwrap()
        ));
        save_settings(
            &mut conn,
            psf_stacking::ids::ProjectId(1),
            ProjectProcessingSettings {
                split_exposure_groups: true,
                process_folder: None,
            },
        )
        .unwrap();
        let first = cached_project_groups(&cache, &conn, psf_stacking::ids::ProjectId(1)).unwrap();
        assert!(!Arc::ptr_eq(&disabled, &first));
        assert_eq!(
            first.by_image[&psf_stacking::ids::ImageId(5)].min_seconds,
            Some(300.0)
        );
        assert!(Arc::ptr_eq(
            &first,
            &cached_project_groups(&cache, &conn, psf_stacking::ids::ProjectId(1)).unwrap()
        ));
        conn.execute(
            "UPDATE acquiredimage SET metadata='{\"ExposureDuration\":600}' WHERE Id=5",
            [],
        )
        .unwrap();
        let updated =
            cached_project_groups(&cache, &conn, psf_stacking::ids::ProjectId(1)).unwrap();
        assert!(!Arc::ptr_eq(&first, &updated));
        assert_eq!(
            updated.by_image[&psf_stacking::ids::ImageId(5)].min_seconds,
            Some(600.0)
        );
        save_settings(&mut conn, psf_stacking::ids::ProjectId(1), unsplit()).unwrap();
        assert!(
            cached_project_groups(&cache, &conn, psf_stacking::ids::ProjectId(1))
                .unwrap()
                .by_image
                .is_empty()
        );
    }

    #[test]
    fn cached_groups_refresh_after_an_external_writer_commits() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.sqlite");
        let mut writer = Connection::open(&path).unwrap();
        writer.execute_batch("CREATE TABLE project(Id INTEGER PRIMARY KEY,guid TEXT);
            INSERT INTO project VALUES(1,'one');
            CREATE TABLE acquiredimage(Id INTEGER PRIMARY KEY,projectid INTEGER,targetid INTEGER,filtername TEXT,metadata TEXT);
            INSERT INTO acquiredimage VALUES(1,1,10,'R','{\"ExposureDuration\":30}');").unwrap();
        save_settings(
            &mut writer,
            psf_stacking::ids::ProjectId(1),
            ProjectProcessingSettings {
                split_exposure_groups: true,
                process_folder: None,
            },
        )
        .unwrap();
        let cache = Mutex::default();
        let conn = Connection::open(&path).unwrap();
        let first = cached_project_groups(&cache, &conn, psf_stacking::ids::ProjectId(1)).unwrap();
        writer
            .execute(
                "UPDATE acquiredimage SET metadata='{\"ExposureDuration\":300}' WHERE Id=1",
                [],
            )
            .unwrap();
        let updated =
            cached_project_groups(&cache, &conn, psf_stacking::ids::ProjectId(1)).unwrap();
        assert!(!Arc::ptr_eq(&first, &updated));
        assert_eq!(
            updated.by_image[&psf_stacking::ids::ImageId(1)].min_seconds,
            Some(300.0)
        );
        assert!(Arc::ptr_eq(
            &updated,
            &cached_project_groups(&cache, &conn, psf_stacking::ids::ProjectId(1)).unwrap()
        ));
    }

    #[test]
    fn bounds_families_and_isolates_unknowns_targets_filters_and_projects() {
        let mut conn = fixture();
        save_settings(
            &mut conn,
            psf_stacking::ids::ProjectId(1),
            ProjectProcessingSettings {
                split_exposure_groups: true,
                process_folder: None,
            },
        )
        .unwrap();
        let groups = load_project_groups(&conn, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .by_image;
        assert_eq!(
            groups[&psf_stacking::ids::ImageId(1)],
            groups[&psf_stacking::ids::ImageId(2)]
        );
        assert_eq!(
            groups[&psf_stacking::ids::ImageId(1)],
            groups[&psf_stacking::ids::ImageId(3)]
        );
        assert_ne!(
            groups[&psf_stacking::ids::ImageId(1)].key,
            groups[&psf_stacking::ids::ImageId(4)].key
        );
        assert_ne!(
            groups[&psf_stacking::ids::ImageId(4)].key,
            groups[&psf_stacking::ids::ImageId(5)].key
        );
        assert_eq!(groups[&psf_stacking::ids::ImageId(6)].key, "unknown");
        assert_eq!(
            groups[&psf_stacking::ids::ImageId(6)],
            groups[&psf_stacking::ids::ImageId(7)]
        );
        assert_eq!(
            groups[&psf_stacking::ids::ImageId(8)].min_seconds,
            Some(12.0)
        );
        assert_eq!(
            groups[&psf_stacking::ids::ImageId(9)].min_seconds,
            Some(12.0)
        );
        assert!(!groups.contains_key(&psf_stacking::ids::ImageId(10)));
        // Project two made no choice, so it follows the default and groups.
        assert!(load_project_groups(&conn, psf_stacking::ids::ProjectId(2))
            .unwrap()
            .by_image
            .contains_key(&psf_stacking::ids::ImageId(10)));
        save_settings(&mut conn, psf_stacking::ids::ProjectId(1), unsplit()).unwrap();
        assert!(load_project_groups(&conn, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .by_image
            .is_empty());
    }

    #[test]
    fn exact_twofold_difference_starts_a_new_family() {
        let mut groups = HashMap::new();
        assign_stream(
            &mut [
                (psf_stacking::ids::ImageId(1), Some(0.1)),
                (psf_stacking::ids::ImageId(2), Some(0.2)),
                (psf_stacking::ids::ImageId(3), Some(0.399)),
                (psf_stacking::ids::ImageId(4), Some(0.4)),
            ],
            &mut groups,
        );
        assert_ne!(
            groups[&psf_stacking::ids::ImageId(1)].key,
            groups[&psf_stacking::ids::ImageId(2)].key
        );
        assert_eq!(
            groups[&psf_stacking::ids::ImageId(2)].key,
            groups[&psf_stacking::ids::ImageId(3)].key
        );
        assert_ne!(
            groups[&psf_stacking::ids::ImageId(3)].key,
            groups[&psf_stacking::ids::ImageId(4)].key
        );
    }

    #[test]
    fn grouping_is_deterministic_and_keeps_key_when_a_family_grows() {
        let mut first = HashMap::new();
        let mut second = HashMap::new();
        assign_stream(
            &mut [
                (psf_stacking::ids::ImageId(2), Some(300.0)),
                (psf_stacking::ids::ImageId(1), Some(10.0)),
                (psf_stacking::ids::ImageId(3), Some(11.0)),
            ],
            &mut first,
        );
        assign_stream(
            &mut [
                (psf_stacking::ids::ImageId(3), Some(11.0)),
                (psf_stacking::ids::ImageId(1), Some(10.0)),
                (psf_stacking::ids::ImageId(4), Some(12.0)),
                (psf_stacking::ids::ImageId(2), Some(300.0)),
            ],
            &mut second,
        );
        for id in [1, 2, 3].map(psf_stacking::ids::ImageId) {
            assert_eq!(first[&id].key, second[&id].key);
        }
    }

    #[test]
    fn settings_follow_guid_and_do_not_leak_to_reused_ids() {
        let mut conn = fixture();
        save_settings(&mut conn, psf_stacking::ids::ProjectId(1), unsplit()).unwrap();
        conn.execute("UPDATE project SET Id=3 WHERE Id=1", [])
            .unwrap();
        assert!(
            !load_settings(&conn, psf_stacking::ids::ProjectId(3))
                .unwrap()
                .split_exposure_groups
        );
        conn.execute("INSERT INTO project VALUES(1,'replacement')", [])
            .unwrap();
        assert!(
            load_settings(&conn, psf_stacking::ids::ProjectId(1))
                .unwrap()
                .split_exposure_groups
        );
    }

    #[test]
    fn small_new_exposure_variations_preserve_existing_family_identity() {
        let mut before = HashMap::new();
        let mut after = HashMap::new();
        assign_stream(
            &mut [
                (psf_stacking::ids::ImageId(1), Some(30.0)),
                (psf_stacking::ids::ImageId(2), Some(30.1)),
                (psf_stacking::ids::ImageId(3), Some(300.0)),
            ],
            &mut before,
        );
        assign_stream(
            &mut [
                (psf_stacking::ids::ImageId(1), Some(30.0)),
                (psf_stacking::ids::ImageId(2), Some(30.1)),
                (psf_stacking::ids::ImageId(3), Some(300.0)),
                (psf_stacking::ids::ImageId(4), Some(29.9)),
                (psf_stacking::ids::ImageId(5), Some(299.9)),
            ],
            &mut after,
        );
        for id in [1, 2, 3].map(psf_stacking::ids::ImageId) {
            assert_eq!(before[&id].key, after[&id].key);
        }
        assert_eq!(
            after[&psf_stacking::ids::ImageId(1)].min_seconds,
            Some(29.9)
        );
        assert_eq!(
            after[&psf_stacking::ids::ImageId(3)].min_seconds,
            Some(299.9)
        );
    }

    #[test]
    fn legacy_project_schema_supports_local_settings() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE project(Id INTEGER PRIMARY KEY); INSERT INTO project VALUES(1);",
        )
        .unwrap();
        save_settings(
            &mut conn,
            psf_stacking::ids::ProjectId(1),
            ProjectProcessingSettings {
                split_exposure_groups: true,
                process_folder: None,
            },
        )
        .unwrap();
        assert!(
            load_settings(&conn, psf_stacking::ids::ProjectId(1))
                .unwrap()
                .split_exposure_groups
        );
    }

    #[test]
    fn ambiguous_guids_keep_settings_local() {
        let mut conn = fixture();
        conn.execute("UPDATE project SET guid='project-one' WHERE Id=2", [])
            .unwrap();
        save_settings(&mut conn, psf_stacking::ids::ProjectId(1), unsplit()).unwrap();
        assert!(
            !load_settings(&conn, psf_stacking::ids::ProjectId(1))
                .unwrap()
                .split_exposure_groups
        );
        assert!(
            load_settings(&conn, psf_stacking::ids::ProjectId(2))
                .unwrap()
                .split_exposure_groups
        );
    }

    #[test]
    fn saved_settings_survive_reopen_and_read_only_access() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.sqlite");
        {
            let mut conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE project(Id INTEGER PRIMARY KEY,guid TEXT); INSERT INTO project VALUES(1,'one');").unwrap();
            save_settings(
                &mut conn,
                psf_stacking::ids::ProjectId(1),
                ProjectProcessingSettings {
                    split_exposure_groups: true,
                    process_folder: None,
                },
            )
            .unwrap();
        }
        let conn =
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert!(
            load_settings(&conn, psf_stacking::ids::ProjectId(1))
                .unwrap()
                .split_exposure_groups
        );
        assert!(matches!(
            load_settings(&conn, psf_stacking::ids::ProjectId(999)),
            Err(AppError::NotFound)
        ));
    }

    #[test]
    fn exposures_accept_recorded_aliases_and_reject_invalid_values() {
        for json in [
            r#"{"ExposureDuration":30}"#,
            r#"{"ExposureTime":"30"}"#,
            r#"{"EXPTIME":30}"#,
            r#"{"ExposureDuration":-1,"ExposureTime":30}"#,
        ] {
            assert_eq!(exposure_seconds_from_metadata(json), Some(30.0));
        }
        for json in [
            "broken",
            "{}",
            r#"{"ExposureDuration":"NaN"}"#,
            r#"{"ExposureDuration":0}"#,
            r#"{"ExposureDuration":"inf"}"#,
        ] {
            assert_eq!(exposure_seconds_from_metadata(json), None);
        }
        assert!(serde_json::from_str::<ProjectProcessingSettings>("{}").is_err());
    }
}
