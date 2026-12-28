//! The fusion database, `fusion.sqlite`: fused projects, the projects and
//! targets they join, and the stacks fused for them. One connection writes;
//! each read has a read-only connection of its own, which the write-ahead
//! log lets run beside a write.

use crate::model::{
    FusedProject, FusedProjectDraft, FusedProjectId, FusedStack, FusedStackId, FusedTarget,
    FusedTargetId, LeftOutSource, Member, StackSource, TargetMember,
};
use psf_stacking::fuse::Cover;
use psf_stacking::ids::DatabaseId;
use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

#[cfg(test)]
mod tests;

/// Marks the file as a fusion database: "PGFU".
const APPLICATION_ID: i32 = 0x5047_4655;
const SCHEMA_VERSION: i32 = 3;
/// How long a statement waits for another process, such as a backup.
const BUSY: Duration = Duration::from_secs(5);

const SCHEMA: &str = "
CREATE TABLE fused_project(
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    cover TEXT NOT NULL,
    mosaic INTEGER NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0));
CREATE TABLE fused_member(
    project TEXT NOT NULL REFERENCES fused_project(id) ON DELETE CASCADE,
    place INTEGER NOT NULL,
    catalog TEXT NOT NULL,
    catalog_name TEXT NOT NULL,
    source_project TEXT NOT NULL,
    source_project_name TEXT NOT NULL,
    PRIMARY KEY(project, catalog, source_project));
CREATE INDEX fused_member_source ON fused_member(catalog, source_project);
CREATE TABLE fused_target(
    id TEXT PRIMARY KEY NOT NULL,
    project TEXT NOT NULL REFERENCES fused_project(id) ON DELETE CASCADE,
    place INTEGER NOT NULL,
    name TEXT NOT NULL,
    panel INTEGER);
CREATE INDEX fused_target_project ON fused_target(project);
CREATE TABLE fused_target_member(
    target TEXT NOT NULL REFERENCES fused_target(id) ON DELETE CASCADE,
    place INTEGER NOT NULL,
    catalog TEXT NOT NULL,
    source_target TEXT NOT NULL,
    PRIMARY KEY(target, catalog, source_target));
CREATE TABLE fused_stack(
    id TEXT PRIMARY KEY NOT NULL,
    project TEXT NOT NULL REFERENCES fused_project(id) ON DELETE CASCADE,
    target TEXT REFERENCES fused_target(id) ON DELETE CASCADE,
    filter TEXT NOT NULL COLLATE NOCASE,
    inputs TEXT NOT NULL,
    canvas TEXT NOT NULL,
    created INTEGER NOT NULL,
    summary TEXT NOT NULL,
    notes TEXT NOT NULL);
CREATE UNIQUE INDEX fused_stack_channel ON fused_stack(project, IFNULL(target, ''), filter);
CREATE TABLE fused_source(
    stack TEXT NOT NULL REFERENCES fused_stack(id) ON DELETE CASCADE,
    place INTEGER NOT NULL,
    catalog TEXT NOT NULL,
    source_project TEXT NOT NULL,
    record TEXT NOT NULL,
    PRIMARY KEY(stack, place));
CREATE INDEX fused_source_project ON fused_source(catalog, source_project);
";

/// Schema 2: a number for each project and target, for the pages and files
/// that identify those of a rig's catalog by their rows. A number is not
/// used again after its project or target is deleted, so that a link or a
/// saved picture never shows another one's stacks.
const NUMBERS: &str = "
CREATE TABLE fused_number(
    number INTEGER PRIMARY KEY AUTOINCREMENT,
    owner TEXT NOT NULL UNIQUE);
INSERT INTO fused_number(owner) SELECT id FROM fused_project ORDER BY rowid;
INSERT INTO fused_number(owner) SELECT id FROM fused_target ORDER BY rowid;
";

/// Schema 3: the projects and targets that a person left out of a fused
/// project on purpose, by GUID.
const DISMISSED: &str = "
CREATE TABLE fused_dismissed(
    project TEXT NOT NULL REFERENCES fused_project(id) ON DELETE CASCADE,
    catalog TEXT NOT NULL,
    source TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY(project, catalog, source));
";

/// Why the fusion database could not do what was asked.
#[derive(Debug)]
pub enum FusionError {
    /// The database could not be read or written.
    Database(rusqlite::Error),
    /// The folder for the database could not be made.
    Io(std::io::Error),
    /// The file is another program's, or another PSF Guard database.
    NotAFusionDatabase(PathBuf),
    /// A newer PSF Guard wrote the file.
    Newer { found: i32 },
    /// The fused project is not there.
    NotFound,
    /// Someone else changed the project since it was read.
    Changed,
    /// The project cannot be saved as described, and why.
    Invalid(String),
    /// The catalog of the fused stacks could not be made, and why.
    Catalog(String),
}

impl std::fmt::Display for FusionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(error) => write!(f, "The fusion database could not be used: {error}"),
            Self::Io(error) => write!(f, "The fusion database could not be opened: {error}"),
            Self::NotAFusionDatabase(path) => write!(
                f,
                "{} is not a fusion database, so PSF Guard left it as it is",
                path.display()
            ),
            Self::Newer { found } => write!(
                f,
                "A newer version of PSF Guard wrote the fusion database (schema {found}). Update \
                 PSF Guard to open it"
            ),
            Self::NotFound => f.write_str("This fused project no longer exists"),
            Self::Changed => f.write_str(
                "This fused project was changed after you opened it. Reload it and try again",
            ),
            Self::Invalid(why) => f.write_str(why),
            Self::Catalog(why) => {
                write!(
                    f,
                    "The fused projects could not be listed for stacks: {why}"
                )
            }
        }
    }
}

impl std::error::Error for FusionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Database(error) => Some(error),
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for FusionError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

impl From<psf_guard_core::catalog::StoreFailure> for FusionError {
    fn from(failure: psf_guard_core::catalog::StoreFailure) -> Self {
        Self::Catalog(failure.to_string())
    }
}

impl psf_guard_core::catalog::StoreError for FusionError {
    fn is_corruption(&self) -> bool {
        matches!(self, Self::Database(error) if psf_guard_core::catalog::is_corruption_error(error))
    }
}

type Result<T> = std::result::Result<T, FusionError>;

/// The fusion database at one path. Its methods block, so a request runs
/// them on a blocking thread.
pub struct FusionStore {
    path: PathBuf,
    writer: Mutex<Connection>,
}

impl FusionStore {
    /// Opens the database at `path`, and makes it when there is no file.
    /// A file that is not a fusion database is left as it is.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(FusionError::Io)?;
        }
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(BUSY)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let application: i32 = tx.pragma_query_value(None, "application_id", |row| row.get(0))?;
        let version: i32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let empty: bool = tx.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema)",
            [],
            |row| row.get(0),
        )?;
        let made = application == 0 && version == 0 && empty;
        if made {
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        } else if application != APPLICATION_ID {
            return Err(FusionError::NotAFusionDatabase(path.to_owned()));
        } else if version > SCHEMA_VERSION {
            return Err(FusionError::Newer { found: version });
        }
        if made || version < 2 {
            tx.execute_batch(NUMBERS)?;
        }
        if made || version < 3 {
            tx.execute_batch(DISMISSED)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        tx.commit()?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        Ok(Self {
            path: path.to_owned(),
            writer: Mutex::new(conn),
        })
    }

    /// Runs `read` on one snapshot of the database.
    fn read<T>(&self, read: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut conn = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY)?;
        let snapshot = conn.transaction()?;
        read(&snapshot)
    }

    /// Runs `write` in a transaction, which is undone when it fails.
    fn write<T>(&self, write: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut conn = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = write(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    /// Every fused project, by name.
    pub fn projects(&self) -> Result<Vec<FusedProject>> {
        self.read(|conn| {
            let ids = conn
                .prepare("SELECT id FROM fused_project ORDER BY name COLLATE NOCASE, id")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<FusedProjectId>>>()?;
            ids.into_iter().map(|id| project(conn, id)).collect()
        })
    }

    pub fn project(&self, id: FusedProjectId) -> Result<FusedProject> {
        self.read(|conn| project(conn, id))
    }

    /// The fused projects that a project of a catalog is part of.
    pub fn projects_with(&self, catalog: &DatabaseId, source: &str) -> Result<Vec<FusedProject>> {
        self.read(|conn| {
            let ids = conn
                .prepare(
                    "SELECT project FROM fused_member WHERE catalog = ?1 AND source_project = ?2
                     ORDER BY project",
                )?
                .query_map(params![catalog, source], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<FusedProjectId>>>()?;
            ids.into_iter().map(|id| project(conn, id)).collect()
        })
    }

    pub fn create(&self, draft: &FusedProjectDraft) -> Result<FusedProject> {
        validate(draft)?;
        let id = FusedProjectId::new();
        self.write(|tx| {
            tx.execute(
                "INSERT INTO fused_project(id, name, cover, mosaic, revision)
                 VALUES(?1, ?2, ?3, ?4, 1)",
                params![
                    id,
                    draft.name.trim(),
                    cover_text(draft.cover)?,
                    draft.mosaic,
                ],
            )?;
            number(tx, &id)?;
            save_members(tx, id, draft, &HashSet::new())?;
            project(tx, id)
        })
    }

    /// Changes a project that was read at `revision`. The stacks of a
    /// target that is no longer in it are forgotten.
    pub fn update(
        &self,
        id: FusedProjectId,
        revision: u64,
        draft: &FusedProjectDraft,
    ) -> Result<FusedProject> {
        validate(draft)?;
        self.write(|tx| {
            let before = project(tx, id)?;
            if before.revision != revision {
                return Err(FusionError::Changed);
            }
            tx.execute(
                "UPDATE fused_project SET name = ?2, cover = ?3, mosaic = ?4,
                        revision = revision + 1 WHERE id = ?1",
                params![
                    id,
                    draft.name.trim(),
                    cover_text(draft.cover)?,
                    draft.mosaic,
                ],
            )?;
            if before.mosaic != draft.mosaic {
                // One stack of all the panels, or one of each: the others
                // are of nothing the project shows any more.
                tx.execute("DELETE FROM fused_stack WHERE project = ?1", [id])?;
            }
            let known = before.targets.iter().map(|target| target.id).collect();
            save_members(tx, id, draft, &known)?;
            project(tx, id)
        })
    }

    /// Forgets a project and its stacks. Nothing in the rigs' catalogs
    /// changes; the caller removes the project's files.
    pub fn delete(&self, id: FusedProjectId) -> Result<()> {
        self.write(
            |tx| match tx.execute("DELETE FROM fused_project WHERE id = ?1", [id])? {
                0 => Err(FusionError::NotFound),
                _ => Ok(()),
            },
        )
    }

    /// Records that these were left out of a project on purpose. The project
    /// keeps its revision, since nothing that is fused changes.
    pub fn dismiss(&self, id: FusedProjectId, sources: &[LeftOutSource]) -> Result<()> {
        self.write(|tx| {
            project(tx, id)?;
            for source in sources {
                tx.execute(
                    "INSERT OR IGNORE INTO fused_dismissed(project, catalog, source)
                     VALUES(?1, ?2, ?3)",
                    params![id, source.catalog, source.guid],
                )?;
            }
            Ok(())
        })
    }

    /// What was left out of a project on purpose.
    pub fn dismissed(&self, id: FusedProjectId) -> Result<Vec<LeftOutSource>> {
        self.read(|conn| {
            Ok(conn
                .prepare("SELECT catalog, source FROM fused_dismissed WHERE project = ?1")?
                .query_map([id], |row| {
                    Ok(LeftOutSource {
                        catalog: row.get(0)?,
                        guid: row.get(1)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Follows a catalog whose registry id or name changed. What a fused
    /// stack recorded of its sources stays as it was written, apart from
    /// the id that its links use.
    pub fn catalog_renamed(
        &self,
        before: &DatabaseId,
        after: &DatabaseId,
        name: &str,
    ) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE fused_member SET catalog = ?2, catalog_name = ?3 WHERE catalog = ?1",
                params![before, after, name],
            )?;
            tx.execute(
                "UPDATE fused_target_member SET catalog = ?2 WHERE catalog = ?1",
                [before, after],
            )?;
            tx.execute(
                "UPDATE fused_source SET catalog = ?2 WHERE catalog = ?1",
                [before, after],
            )?;
            tx.execute(
                "UPDATE fused_dismissed SET catalog = ?2 WHERE catalog = ?1",
                [before, after],
            )?;
            Ok(())
        })
    }

    /// Keeps a fused stack in place of the channel's last one, and returns
    /// the id of the one it replaces, whose files the caller removes.
    pub fn keep_stack(&self, stack: &FusedStack) -> Result<Option<FusedStackId>> {
        let notes = serde_json::to_string(&stack.notes).map_err(unreadable)?;
        self.write(|tx| {
            // The project may have been deleted while the stack was made.
            project(tx, stack.project)?;
            let replaced = tx
                .query_row(
                    "SELECT id FROM fused_stack
                     WHERE project = ?1 AND target IS ?2 AND filter = ?3",
                    params![stack.project, stack.target, stack.filter],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(replaced) = replaced {
                let replaced: FusedStackId = replaced;
                tx.execute("DELETE FROM fused_stack WHERE id = ?1", [replaced])?;
            }
            tx.execute(
                "INSERT INTO fused_stack(id, project, target, filter, inputs, canvas, created, summary, notes)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    stack.id,
                    stack.project,
                    stack.target,
                    stack.filter,
                    stack.inputs,
                    stack.canvas,
                    stack.created_unix_seconds,
                    stack.summary,
                    notes,
                ],
            )?;
            for (place, source) in stack.sources.iter().enumerate() {
                tx.execute(
                    "INSERT INTO fused_source(stack, place, catalog, source_project, record)
                     VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![
                        stack.id,
                        place as i64,
                        source.catalog,
                        source.project,
                        serde_json::to_string(source).map_err(unreadable)?,
                    ],
                )?;
            }
            Ok(replaced)
        })
    }

    /// The finished stacks of a project, by target and filter.
    pub fn stacks(&self, id: FusedProjectId) -> Result<Vec<FusedStack>> {
        self.read(|conn| {
            let ids = conn
                .prepare(
                    "SELECT fused_stack.id FROM fused_stack
                     LEFT JOIN fused_target ON fused_target.id = fused_stack.target
                     WHERE fused_stack.project = ?1
                     ORDER BY fused_target.place, fused_stack.filter",
                )?
                .query_map([id], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<FusedStackId>>>()?;
            ids.into_iter().map(|id| stack(conn, id)).collect()
        })
    }

    pub fn stack(&self, id: FusedStackId) -> Result<FusedStack> {
        self.read(|conn| stack(conn, id))
    }
}

/// A record this version cannot write or read back.
fn unreadable(error: serde_json::Error) -> FusionError {
    FusionError::Database(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

fn cover_text(cover: Cover) -> Result<String> {
    serde_json::to_string(&cover).map_err(unreadable)
}

fn json<T: serde::de::DeserializeOwned>(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<T> {
    let text: String = row.get(at)?;
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, Box::new(error))
    })
}

/// Refuses a project that has nothing to fuse, or that would count one
/// target twice.
fn validate(draft: &FusedProjectDraft) -> Result<()> {
    let invalid = |why: &str| Err(FusionError::Invalid(why.into()));
    if draft.name.trim().is_empty() {
        return invalid("Enter a name for the fused project");
    }
    let members: HashSet<_> = draft
        .members
        .iter()
        .map(|member| (&member.catalog, &member.project))
        .collect();
    if members.len() != draft.members.len() {
        return invalid("A project is in the list twice");
    }
    if members.len() < 2 {
        return invalid("Choose at least two projects to fuse");
    }
    if draft.targets.is_empty() {
        return invalid("Choose the targets to fuse");
    }
    let catalogs: HashSet<_> = draft.members.iter().map(|member| &member.catalog).collect();
    let mut seen = HashSet::new();
    for target in &draft.targets {
        if target.name.trim().is_empty() {
            return invalid("Enter a name for each target");
        }
        if target.members.is_empty() {
            return Err(FusionError::Invalid(format!(
                "Choose a rig's target for {}",
                target.name.trim()
            )));
        }
        for member in &target.members {
            if !catalogs.contains(&member.catalog) {
                return Err(FusionError::Invalid(format!(
                    "{} has a target of a database that is not in the project",
                    target.name.trim()
                )));
            }
            if !seen.insert(member) {
                return Err(FusionError::Invalid(format!(
                    "One rig's target is matched twice, the second time in {}",
                    target.name.trim()
                )));
            }
        }
    }
    Ok(())
}

/// Gives a new project or target its number.
fn number(tx: &Transaction<'_>, owner: &dyn rusqlite::ToSql) -> Result<()> {
    tx.execute("INSERT INTO fused_number(owner) VALUES(?1)", [owner])?;
    Ok(())
}

/// Writes a project's members and targets. A target of the draft with an id
/// in `known` keeps it, and its stacks.
fn save_members(
    tx: &Transaction<'_>,
    id: FusedProjectId,
    draft: &FusedProjectDraft,
    known: &HashSet<FusedTargetId>,
) -> Result<()> {
    tx.execute("DELETE FROM fused_member WHERE project = ?1", [id])?;
    for (place, member) in draft.members.iter().enumerate() {
        tx.execute(
            "INSERT INTO fused_member(project, place, catalog, catalog_name, source_project,
                                      source_project_name) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                place as i64,
                member.catalog,
                member.catalog_name,
                member.project,
                member.project_name,
            ],
        )?;
    }
    let mut kept = HashSet::new();
    for (place, target) in draft.targets.iter().enumerate() {
        let target_id = match target.id {
            Some(target_id) if known.contains(&target_id) => target_id,
            Some(_) => {
                return Err(FusionError::Invalid(format!(
                    "{} is not a target of this fused project",
                    target.name.trim()
                )));
            }
            None => {
                let target_id = FusedTargetId::new();
                number(tx, &target_id)?;
                target_id
            }
        };
        if !kept.insert(target_id) {
            return Err(FusionError::Invalid(format!(
                "{} is in the list twice",
                target.name.trim()
            )));
        }
        tx.execute(
            "INSERT INTO fused_target(id, project, place, name, panel) VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET place = ?3, name = ?4, panel = ?5",
            params![
                target_id,
                id,
                place as i64,
                target.name.trim(),
                target.panel
            ],
        )?;
        tx.execute(
            "DELETE FROM fused_target_member WHERE target = ?1",
            [target_id],
        )?;
        for (place, member) in target.members.iter().enumerate() {
            tx.execute(
                "INSERT INTO fused_target_member(target, place, catalog, source_target)
                 VALUES(?1, ?2, ?3, ?4)",
                params![target_id, place as i64, member.catalog, member.target],
            )?;
        }
    }
    for gone in known.difference(&kept) {
        tx.execute("DELETE FROM fused_target WHERE id = ?1", [gone])?;
    }
    Ok(())
}

fn project(conn: &Connection, id: FusedProjectId) -> Result<FusedProject> {
    let mut found = conn
        .query_row(
            "SELECT name, cover, mosaic, revision, number FROM fused_project
             JOIN fused_number ON owner = id WHERE id = ?1",
            [id],
            |row| {
                Ok(FusedProject {
                    id,
                    number: row.get(4)?,
                    name: row.get(0)?,
                    cover: json(row, 1)?,
                    mosaic: row.get(2)?,
                    members: Vec::new(),
                    targets: Vec::new(),
                    revision: row.get::<_, i64>(3)? as u64,
                })
            },
        )
        .optional()?
        .ok_or(FusionError::NotFound)?;
    found.members = conn
        .prepare(
            "SELECT catalog, catalog_name, source_project, source_project_name
             FROM fused_member WHERE project = ?1 ORDER BY place",
        )?
        .query_map([id], |row| {
            Ok(Member {
                catalog: row.get(0)?,
                catalog_name: row.get(1)?,
                project: row.get(2)?,
                project_name: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    found.targets = conn
        .prepare(
            "SELECT id, name, panel, number FROM fused_target
             JOIN fused_number ON owner = id WHERE project = ?1 ORDER BY place",
        )?
        .query_map([id], |row| {
            Ok(FusedTarget {
                id: row.get(0)?,
                name: row.get(1)?,
                panel: row.get(2)?,
                number: row.get(3)?,
                members: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut members = conn.prepare(
        "SELECT catalog, source_target FROM fused_target_member WHERE target = ?1 ORDER BY place",
    )?;
    for target in &mut found.targets {
        target.members = members
            .query_map([target.id], |row| {
                Ok(TargetMember {
                    catalog: row.get(0)?,
                    target: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(found)
}

fn stack(conn: &Connection, id: FusedStackId) -> Result<FusedStack> {
    let mut found = conn
        .query_row(
            "SELECT project, target, filter, inputs, canvas, created, summary, notes
             FROM fused_stack WHERE id = ?1",
            [id],
            |row| {
                Ok(FusedStack {
                    id,
                    project: row.get(0)?,
                    target: row.get(1)?,
                    filter: row.get(2)?,
                    inputs: row.get(3)?,
                    canvas: row.get(4)?,
                    created_unix_seconds: row.get(5)?,
                    summary: row.get(6)?,
                    notes: json(row, 7)?,
                    sources: Vec::new(),
                })
            },
        )
        .optional()?
        .ok_or(FusionError::NotFound)?;
    found.sources = conn
        .prepare("SELECT catalog, record FROM fused_source WHERE stack = ?1 ORDER BY place")?
        .query_map([id], |row| {
            Ok(StackSource {
                // A catalog whose id changed is linked by its id now.
                catalog: row.get(0)?,
                ..json(row, 1)?
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(found)
}
