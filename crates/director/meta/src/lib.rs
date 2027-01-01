//! Coordinator identities, never TS catalog tables or local execution evidence.
//! Opening is explicit: no startup hook, path discovery, catalog import, or HTTP.

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{fmt, path::Path, time::Duration};
pub use uuid::Uuid;
pub mod activation;
pub mod allocation;
pub mod catalog;
pub mod catalog_rig;
pub mod client;
pub mod collaboration;
pub mod collaboration_connection;
pub mod collaboration_leave;
pub mod configuration;
pub mod draft_import;
pub mod equipment_report;
pub mod framing;
pub mod inbox;
pub mod liveness;
pub mod merge;
pub mod moonlight;
pub mod night_availability;
pub mod night_forecast;
pub mod night_override;
pub mod operation_inbox;
pub mod plan;
pub mod preferences;
pub mod profile;
pub mod program_issue;
pub mod project;
pub mod rig_removal;
pub mod site_forecast;
pub mod site_profile;
mod storage;
pub mod templates;
pub mod transfer;
pub mod weather;
pub mod workload;

/// The most plans the plan list shows and a project order can rank. Every
/// Target Scheduler project becomes a plan, so both follow the same bound.
pub const MAX_PLANS: usize = 1024;

/// The N.I.N.A. profile PSF Guard gives rows no profile has claimed yet. No
/// N.I.N.A. profile has this id: the Sync plugin writes these rows into the
/// profile it runs in. The plugin holds the same value, so it must not change.
pub const SYNC_PLACED_PROFILE: &str = "00000000-0000-4000-8000-505346475244";

#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    InvalidInput,
    ForeignDatabase,
    UnsupportedSchema,
    CorruptDatabase,
    Conflict,
    NotFound,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(_) => f.write_str("Director meta database operation failed"),
            Self::Io(_) => f.write_str("Director meta file operation failed"),
            other => write!(f, "Director meta: {other:?}"),
        }
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(error) => Some(error),
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "DirectorIdentity"))]
pub struct NamedIdentity {
    pub id: Uuid,
    pub name: String,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "DirectorIdentityPage"))]
pub struct IdentityPage {
    pub items: Vec<NamedIdentity>,
    pub next_after: Option<Uuid>,
}

/// The originating catalog identity is not a URL slug, file name or telescope.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "DirectorCatalogIdentity"))]
pub struct CatalogIdentity {
    pub id: Uuid,
    pub origin_instance_id: Uuid,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProjectLink {
    pub project_id: Uuid,
    pub catalog_id: Uuid,
    pub source_project_guid: Uuid,
}

/// Local blocking storage. Hosts must not hold this across network operations.
/// Database-backed rig bindings are explicit; names never establish identity.
/// One snapshot of the store for a run of reads: every statement made
/// through it sees the same committed state, whatever commits meanwhile.
/// Without one, each statement on a reader sees its own moment, and a read
/// that compares two of them can catch a write half done.
///
/// A read transaction takes no write lock: in WAL mode writers carry on
/// beside it. Inside a transaction already open on the connection the
/// snapshot is that transaction's, so snapshots nest. Dropping it without
/// [`Snapshot::end`], after an error or a panic, ends it too, so a pooled
/// reader never keeps an old snapshot.
pub struct Snapshot<'a> {
    connection: &'a Connection,
    /// This snapshot began the read transaction, and so ends it.
    began: bool,
}

impl<'a> Snapshot<'a> {
    pub(crate) fn begin(connection: &'a Connection) -> Result<Self, Error> {
        let began = connection.is_autocommit();
        if began {
            connection.execute_batch("BEGIN DEFERRED")?;
        }
        Ok(Self { connection, began })
    }

    /// End the read transaction this snapshot began. If the end fails, the
    /// transaction is rolled back, so the connection never keeps an old
    /// snapshot for its next reads.
    pub fn end(mut self) -> Result<(), Error> {
        if std::mem::take(&mut self.began)
            && let Err(error) = self.connection.execute_batch("COMMIT")
        {
            let _ = self.connection.execute_batch("ROLLBACK");
            return Err(error.into());
        }
        Ok(())
    }
}

impl std::ops::Deref for Snapshot<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.connection
    }
}

impl Drop for Snapshot<'_> {
    fn drop(&mut self) {
        if self.began {
            let _ = self.connection.execute_batch("ROLLBACK");
        }
    }
}

pub struct MetaStore {
    connection: Connection,
    instance_id: Uuid,
    /// Rows [`MetaStore::record_status`] and [`MetaStore::record_contact`]
    /// wrote on this connection.
    liveness_rows: u64,
    /// The memory [`MetaStore::keep_liveness`] made, kept current as this
    /// connection writes statuses, contacts and weather.
    liveness: Option<std::sync::Arc<liveness::Liveness>>,
}

impl MetaStore {
    /// One snapshot of the store for the reads made until it ends; see
    /// [`Snapshot`]. A host reading on a pooled reader takes one around
    /// each operation.
    pub fn snapshot(&self) -> Result<Snapshot<'_>, Error> {
        Snapshot::begin(&self.connection)
    }

    /// No transaction is open on this connection: a pooled reader can be
    /// handed to the next operation without an old snapshot.
    pub fn is_idle(&self) -> bool {
        self.connection.is_autocommit()
    }

    pub fn instance_id(&self) -> Uuid {
        self.instance_id
    }

    /// How many rows this connection has written since it opened, leaving
    /// out a rig's status and contact records, which change each time a
    /// plugin calls in and which nothing planned from the store reads. A
    /// caller compares two readings to tell whether anything it plans from
    /// may have changed.
    pub fn planning_rows_written(&self) -> u64 {
        self.connection.total_changes() - self.liveness_rows
    }

    /// Run a write of a rig's liveness: what [`Self::planning_rows_written`]
    /// leaves out.
    fn writing_liveness<T>(
        &mut self,
        write: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let before = self.connection.total_changes();
        let result = write(self);
        self.liveness_rows += self.connection.total_changes() - before;
        result
    }

    /// Caller-minted stable IDs make retries explicit. Same ID and different
    /// content is a conflict; duplicate names intentionally remain independent.
    pub fn create_project(&mut self, id: Uuid, name: &str) -> Result<NamedIdentity, Error> {
        self.create_named(Kind::Project, id, name)
    }
    pub fn create_rig(&mut self, id: Uuid, name: &str) -> Result<NamedIdentity, Error> {
        self.create_named(Kind::Rig, id, name)
    }
    pub fn project(&self, id: Uuid) -> Result<Option<NamedIdentity>, Error> {
        read_named(&self.connection, Kind::Project, id)
    }
    pub fn rig(&self, id: Uuid) -> Result<Option<NamedIdentity>, Error> {
        read_named(&self.connection, Kind::Rig, id)
    }
    /// Stable ID ordering, not display-name matching. Each page is a fresh read;
    /// concurrent inserts before the cursor appear on the next complete listing.
    pub fn projects(&self, after: Option<Uuid>, limit: usize) -> Result<IdentityPage, Error> {
        self.list_named(Kind::Project, after, limit)
    }
    pub fn rigs(&self, after: Option<Uuid>, limit: usize) -> Result<IdentityPage, Error> {
        self.list_named(Kind::Rig, after, limit)
    }
    pub fn rename_project(
        &mut self,
        id: Uuid,
        revision: u64,
        name: &str,
    ) -> Result<NamedIdentity, Error> {
        self.rename(Kind::Project, id, revision, name)
    }
    pub fn rename_rig(
        &mut self,
        id: Uuid,
        revision: u64,
        name: &str,
    ) -> Result<NamedIdentity, Error> {
        self.rename(Kind::Rig, id, revision, name)
    }

    pub fn register_catalog(&mut self, catalog: CatalogIdentity) -> Result<(), Error> {
        valid_id(catalog.id)?;
        valid_id(catalog.origin_instance_id)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        register_catalog_on(&tx, catalog)?;
        tx.commit()?;
        Ok(())
    }

    /// Link a source's GUID explicitly. A source project cannot silently move to
    /// another global project; that will require a separately reviewed workflow.
    pub fn link_project(&mut self, link: ProjectLink) -> Result<(), Error> {
        valid_id(link.project_id)?;
        valid_id(link.catalog_id)?;
        valid_id(link.source_project_guid)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if read_named(&tx, Kind::Project, link.project_id)?.is_none()
            || !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM catalog WHERE id=?1)",
                [link.catalog_id.to_string()],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Err(Error::NotFound);
        }
        let old: Option<String> = tx.query_row("SELECT project_id FROM project_catalog WHERE catalog_id=?1 AND source_project_guid=?2",
            params![link.catalog_id.to_string(), link.source_project_guid.to_string()], |row| row.get(0)).optional()?;
        if let Some(project) = old {
            if parse_id(&project)? != link.project_id {
                return Err(Error::Conflict);
            }
        } else {
            tx.execute("INSERT INTO project_catalog(project_id,catalog_id,source_project_guid) VALUES(?1,?2,?3)",
                params![link.project_id.to_string(), link.catalog_id.to_string(), link.source_project_guid.to_string()])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The global project a source GUID is linked to in any catalog. Sync
    /// copies keep GUIDs, so the same project on two rigs meets here.
    pub fn project_for_source_guid(&self, source_project: Uuid) -> Result<Option<Uuid>, Error> {
        valid_id(source_project)?;
        let id: Option<String> = self
            .connection
            .query_row(
                "SELECT project_id FROM project_catalog WHERE source_project_guid=?1 ORDER BY catalog_id LIMIT 1",
                [source_project.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        id.map(|value| parse_id(&value)).transpose()
    }

    pub fn linked_project(
        &self,
        catalog: Uuid,
        source_project: Uuid,
    ) -> Result<Option<Uuid>, Error> {
        valid_id(catalog)?;
        valid_id(source_project)?;
        let id: Option<String> = self.connection.query_row(
            "SELECT project_id FROM project_catalog WHERE catalog_id=?1 AND source_project_guid=?2",
            params![catalog.to_string(), source_project.to_string()], |row| row.get(0)).optional()?;
        id.map(|value| parse_id(&value)).transpose()
    }

    fn create_named(&mut self, kind: Kind, id: Uuid, name: &str) -> Result<NamedIdentity, Error> {
        valid_id(id)?;
        valid_name(name)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = if let Some(record) = read_named(&tx, kind, id)? {
            if record.name != name {
                return Err(Error::Conflict);
            }
            record
        } else {
            tx.execute(
                &format!(
                    "INSERT INTO {}(id,name,revision) VALUES(?1,?2,1)",
                    kind.table()
                ),
                params![id.to_string(), name],
            )?;
            NamedIdentity {
                id,
                name: name.into(),
                revision: 1,
            }
        };
        tx.commit()?;
        Ok(result)
    }

    fn list_named(
        &self,
        kind: Kind,
        after: Option<Uuid>,
        limit: usize,
    ) -> Result<IdentityPage, Error> {
        if !(1..=256).contains(&limit) {
            return Err(Error::InvalidInput);
        }
        if let Some(id) = after {
            valid_id(id)?;
        }
        let cursor = after.map(|id| id.to_string()).unwrap_or_default();
        let mut stmt = self.connection.prepare(&format!(
            "SELECT id,name,revision FROM {} WHERE id>?1 ORDER BY id LIMIT ?2",
            kind.table()
        ))?;
        let rows = stmt.query_map(params![cursor, (limit + 1) as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let mut items = Vec::with_capacity(limit + 1);
        for row in rows {
            let (id, name, revision) = row?;
            items.push(named(parse_id(&id)?, name, revision)?);
        }
        let next_after = if items.len() > limit {
            items.pop();
            items.last().map(|item| item.id)
        } else {
            None
        };
        Ok(IdentityPage { items, next_after })
    }

    fn rename(
        &mut self,
        kind: Kind,
        id: Uuid,
        expected: u64,
        name: &str,
    ) -> Result<NamedIdentity, Error> {
        valid_name(name)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut record = read_named(&tx, kind, id)?.ok_or(Error::NotFound)?;
        if record.revision != expected {
            return Err(Error::Conflict);
        }
        if record.name != name {
            record.revision = record
                .revision
                .checked_add(1)
                .filter(|v| *v <= i64::MAX as u64)
                .ok_or(Error::Conflict)?;
            tx.execute(
                &format!(
                    "UPDATE {} SET name=?1,revision=?2 WHERE id=?3",
                    kind.table()
                ),
                params![
                    name,
                    i64::try_from(record.revision).map_err(|_| Error::Conflict)?,
                    id.to_string()
                ],
            )?;
            record.name = name.into();
        }
        tx.commit()?;
        Ok(record)
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Project,
    Rig,
    Site,
}
impl Kind {
    fn table(self) -> &'static str {
        match self {
            Self::Project => "global_project",
            Self::Rig => "rig",
            Self::Site => "site",
        }
    }
}
fn register_catalog_on(connection: &Connection, catalog: CatalogIdentity) -> Result<(), Error> {
    valid_id(catalog.id)?;
    valid_id(catalog.origin_instance_id)?;
    let existing: Option<String> = connection
        .query_row(
            "SELECT origin_instance_id FROM catalog WHERE id=?1",
            [catalog.id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(origin) = existing {
        if parse_id(&origin)? != catalog.origin_instance_id {
            return Err(Error::Conflict);
        }
    } else {
        connection.execute(
            "INSERT INTO catalog(id,origin_instance_id) VALUES(?1,?2)",
            params![
                catalog.id.to_string(),
                catalog.origin_instance_id.to_string()
            ],
        )?;
    }
    Ok(())
}

fn valid_id(id: Uuid) -> Result<(), Error> {
    if id.is_nil() {
        Err(Error::InvalidInput)
    } else {
        Ok(())
    }
}
fn parse_id(value: &str) -> Result<Uuid, Error> {
    let id = Uuid::parse_str(value).map_err(|_| Error::CorruptDatabase)?;
    if id.is_nil() || id.to_string() != value {
        return Err(Error::CorruptDatabase);
    }
    Ok(id)
}
fn valid_name(name: &str) -> Result<(), Error> {
    if name.is_empty()
        || name.len() > 512
        || name.trim() != name
        || name.chars().any(char::is_control)
    {
        Err(Error::InvalidInput)
    } else {
        Ok(())
    }
}
fn read_named(conn: &Connection, kind: Kind, id: Uuid) -> Result<Option<NamedIdentity>, Error> {
    valid_id(id)?;
    let record: Option<(String, i64)> = conn
        .query_row(
            &format!("SELECT name,revision FROM {} WHERE id=?1", kind.table()),
            [id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    record
        .map(|(name, revision)| named(id, name, revision))
        .transpose()
}
fn named(id: Uuid, name: String, revision: i64) -> Result<NamedIdentity, Error> {
    valid_name(&name).map_err(|_| Error::CorruptDatabase)?;
    if revision <= 0 {
        return Err(Error::CorruptDatabase);
    }
    Ok(NamedIdentity {
        id,
        name,
        revision: revision as u64,
    })
}
