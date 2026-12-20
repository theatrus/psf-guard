//! The catalog bundle: the wire format two PSF Guard servers, or a
//! server and a sync client, exchange. A bundle carries the rows of the
//! Target Scheduler tables an operation reads, and the receiver writes
//! them into a scratch database it then syncs from.

use anyhow::Context as _;
use base64::Engine as _;
use chrono::{DateTime, SecondsFormat, Utc};
use psf_guard_api::error::AppError;
use psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags;
use rusqlite::{
    params_from_iter,
    types::{Value, ValueRef},
    Connection, OpenFlags,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path as FsPath, PathBuf},
};
use uuid::Uuid;

const MAX_BUNDLE_ROWS: usize = 1_000_000;
pub const PROTOCOL_VERSION: u32 = 1;

const PLANNING_TABLES: &[&str] = &[
    "exposuretemplate",
    "project",
    "ruleweight",
    "target",
    "exposureplan",
];
const MERGE_TABLES: &[&str] = &[
    "exposuretemplate",
    "project",
    "ruleweight",
    "target",
    "exposureplan",
    "acquiredimage",
    "imagedata",
];
/// PSF Guard tables a merge carries only when both ends know them. An
/// older peer rejects a bundle naming a table it does not know, so a sender
/// includes each only for a receiver that advertises its capability
/// ([`FRAME_DERIVATIVES_CAPABILITY`], [`PROJECT_TOMBSTONES_CAPABILITY`],
/// [`TEMPLATE_TOMBSTONES_CAPABILITY`]),
/// and an export includes each only when the client asks for it. A
/// receiver that gets none leaves its own records alone.
const OPTIONAL_MERGE_TABLES: &[&str] = &[
    FRAME_DERIVATIVES_TABLE,
    PROJECT_TOMBSTONES_TABLE,
    TEMPLATE_TOMBSTONES_TABLE,
];
/// PSF Guard tables a planning push carries only when both ends know them,
/// on the same terms as [`OPTIONAL_MERGE_TABLES`].
const OPTIONAL_PLANNING_TABLES: &[&str] = &[PROJECT_TOMBSTONES_TABLE, TEMPLATE_TOMBSTONES_TABLE];

const FRAME_DERIVATIVES_TABLE: &str = "psf_guard_frame_derivative";
/// Projects the sending catalog deleted, standing or allowed back. A
/// bundle carries only the `project_guid` (a UUID), `name`, `removed_at`
/// and `allowed_back_at` columns.
pub const PROJECT_TOMBSTONES_TABLE: &str = "psf_guard_removed_project";
/// The columns of [`PROJECT_TOMBSTONES_TABLE`] a bundle carries.
const PROJECT_TOMBSTONE_COLUMNS: &[&str] =
    &["project_guid", "name", "removed_at", "allowed_back_at"];
/// Exposure templates the sending catalog deleted. A bundle carries only
/// the `template_guid` (a UUID), `name` and `removed_at` columns.
pub const TEMPLATE_TOMBSTONES_TABLE: &str = psf_guard_frames::commands::template_removal::TABLE;
/// The columns of [`TEMPLATE_TOMBSTONES_TABLE`] a bundle carries.
pub const TEMPLATE_TOMBSTONE_COLUMNS: &[&str] = &["template_guid", "name", "removed_at"];

/// The capability that says a peer reads and writes pairing records.
pub const FRAME_DERIVATIVES_CAPABILITY: &str = "frame_derivatives_v1";
/// The capability that says a peer reads the projects a catalog deleted
/// from merge and planning bundles, and deletes them in its own catalog
/// when nothing was captured for them there.
pub const PROJECT_TOMBSTONES_CAPABILITY: &str = "project_tombstones_v1";
/// The capability that says a peer reads the exposure templates a catalog
/// deleted from merge and planning bundles, and deletes them in its own
/// catalog when no exposure plan there uses them.
pub const TEMPLATE_TOMBSTONES_CAPABILITY: &str = "template_tombstones_v1";

/// Which optional PSF Guard tables a bundle may carry: the ones the
/// receiver can read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OptionalTables {
    /// Pairing records of calibrated copies (merge only).
    pub frame_derivatives: bool,
    /// Projects the catalog deleted (merge and planning).
    pub project_tombstones: bool,
    /// Exposure templates the catalog deleted (merge and planning).
    pub template_tombstones: bool,
}

impl OptionalTables {
    /// Every optional table a peer with these capabilities reads.
    pub fn from_capabilities(capabilities: &[String]) -> Self {
        let has = |wanted: &str| capabilities.iter().any(|name| name == wanted);
        Self {
            frame_derivatives: has(FRAME_DERIVATIVES_CAPABILITY),
            project_tombstones: has(PROJECT_TOMBSTONES_CAPABILITY),
            template_tombstones: has(TEMPLATE_TOMBSTONES_CAPABILITY),
        }
    }

    fn includes(self, table: &str) -> bool {
        match table {
            FRAME_DERIVATIVES_TABLE => self.frame_derivatives,
            PROJECT_TOMBSTONES_TABLE => self.project_tombstones,
            TEMPLATE_TOMBSTONES_TABLE => self.template_tombstones,
            _ => false,
        }
    }
}

/// A grade push reads its source rows through the scheduler's own
/// project/target join, so the bundle has to carry those two tables even
/// though nothing in them is ever written. Without them the materialized
/// source is not a Target Scheduler database and the read fails outright.
const GRADE_TABLES: &[&str] = &["project", "target", "acquiredimage"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncOperation {
    Merge,
    PushPlanning,
    PushGrades,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogIdentity {
    pub id: String,
    pub product: String,
    pub product_version: String,
    pub schema_version: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleColumn {
    pub name: String,
    pub declared_type: String,
    pub not_null: bool,
    pub primary_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleRow {
    pub values: Vec<WireValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleTable {
    pub columns: Vec<BundleColumn>,
    pub rows: Vec<BundleRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireValueKind {
    Null,
    Integer,
    Real,
    Text,
    Blob,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireValue {
    pub kind: WireValueKind,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogBundle {
    pub protocol_version: u32,
    pub bundle_id: String,
    pub created_at_utc: String,
    pub operation: SyncOperation,
    pub source: CatalogIdentity,
    pub tables: BTreeMap<String, BundleTable>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload_sha256: Option<String>,
}

pub fn validate_bundle(bundle: &CatalogBundle) -> Result<(), AppError> {
    validate_bundle_within(bundle, MAX_BUNDLE_ROWS)
}

/// The row budget is a parameter so a test can exercise the limit without
/// building a million rows.
pub fn validate_bundle_within(bundle: &CatalogBundle, max_rows: usize) -> Result<(), AppError> {
    require_protocol(bundle.protocol_version)?;
    Uuid::parse_str(&bundle.bundle_id)
        .map_err(|_| AppError::BadRequest("bundle_id must be a UUID".into()))?;
    DateTime::parse_from_rfc3339(&bundle.created_at_utc)
        .map_err(|_| AppError::BadRequest("created_at_utc must be RFC 3339".into()))?;
    if bundle.source.schema_version < 22 {
        return Err(AppError::BadRequest(
            "Target Scheduler schema 22 or newer is required".into(),
        ));
    }
    for required in required_tables(bundle.operation) {
        if !bundle.tables.contains_key(*required) {
            return Err(AppError::BadRequest(format!(
                "bundle is missing the {required} table, which this operation needs"
            )));
        }
    }

    let allowed = allowed_tables(bundle.operation);
    let optional = optional_tables(bundle.operation);
    let mut row_count = 0usize;
    for (name, table) in &bundle.tables {
        if !(allowed.contains(&name.as_str()) || optional.contains(&name.as_str()))
            || !valid_identifier(name)
        {
            return Err(AppError::BadRequest(format!(
                "table {name} is not syncable for this operation"
            )));
        }
        if table.columns.is_empty()
            || table.columns.len() > 256
            || table
                .columns
                .iter()
                .any(|column| !valid_identifier(&column.name))
        {
            return Err(AppError::BadRequest(format!(
                "table {name} has invalid columns"
            )));
        }
        for row in &table.rows {
            if row.values.len() != table.columns.len() {
                return Err(AppError::BadRequest(format!(
                    "table {name} contains a row with the wrong value count"
                )));
            }
        }
        row_count = row_count.saturating_add(table.rows.len());
    }
    if row_count > max_rows {
        return Err(AppError::BadRequest(format!(
            "bundle exceeds the {max_rows} row limit"
        )));
    }
    Ok(())
}

/// Where a materialized bundle borrows the definition of a table it left
/// out: the destination catalog, or a file.
#[derive(Clone, Copy)]
pub enum Template<'a> {
    Catalog(&'a psf_guard_core::catalog::Catalog),
    File(&'a FsPath),
}

impl Template<'_> {
    fn path(&self) -> &FsPath {
        match self {
            Self::Catalog(catalog) => FsPath::new(&catalog.database_path),
            Self::File(path) => path,
        }
    }

    fn open(&self) -> anyhow::Result<crate::scheduler_sync_run::SyncSide<'_>> {
        Ok(match self {
            Self::Catalog(catalog) => crate::scheduler_sync_run::SyncSide::Read(catalog.reader()),
            Self::File(path) => crate::scheduler_sync_run::SyncSide::File(
                open_scheduler_connection_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?,
            ),
        })
    }
}

pub fn materialize_bundle(
    path: &FsPath,
    template_source: Template<'_>,
    bundle: &CatalogBundle,
) -> anyhow::Result<()> {
    let template_path = template_source.path();
    let mut connection = Connection::open(path)?;
    // The snapshot is scratch state: on a crash it is discarded and the
    // client re-uploads, so buying durability with fsyncs is pure waste.
    connection.execute_batch(
        "PRAGMA journal_mode=DELETE; PRAGMA foreign_keys=OFF; PRAGMA synchronous=OFF;",
    )?;
    // One transaction for the whole snapshot. Row inserts outside a
    // transaction each autocommit — a large grades bundle meant thousands
    // of journal round-trips — and a failure mid-bundle left a partial
    // snapshot file behind. Now it is one commit, and an error rolls the
    // whole materialization back to an empty database.
    let transaction = connection.transaction()?;
    let mut template = None;
    for table_name in allowed_tables(bundle.operation) {
        if let Some(table) = bundle.tables.get(*table_name) {
            create_bundle_table(&transaction, table_name, table)?;
            insert_bundle_rows(&transaction, table_name, table)?;
        } else {
            // An omitted optional table still has to exist for the sync
            // engine to read, so borrow the destination's own DDL. One
            // connection serves every miss.
            if template.is_none() {
                template =
                    Some(
                        template_source
                            .open()
                            .with_context(|| LiveDestinationCatalogAccess {
                                path: template_path.to_path_buf(),
                                table: (*table_name).to_string(),
                            })?,
                    );
            }
            let template = template.as_ref().expect("template connection is open");
            create_empty_table_from_template(&transaction, template, table_name).with_context(
                || LiveDestinationCatalogAccess {
                    path: template_path.to_path_buf(),
                    table: (*table_name).to_string(),
                },
            )?;
        }
    }
    // Optional tables exist only when the sender sent them; the sync engine
    // reads a missing one as "nothing to carry".
    for table_name in optional_tables(bundle.operation) {
        if let Some(table) = bundle.tables.get(*table_name) {
            create_bundle_table(&transaction, table_name, table)?;
            insert_bundle_rows(&transaction, table_name, table)?;
        }
    }
    transaction.pragma_update(None, "user_version", bundle.source.schema_version)?;
    transaction.commit()?;
    Ok(())
}

/// A bundle that left out a table and would have the receiver read it from
/// the live destination catalog instead of the scratch copy.
#[derive(Debug)]
pub struct LiveDestinationCatalogAccess {
    pub path: PathBuf,
    pub table: String,
}

impl std::fmt::Display for LiveDestinationCatalogAccess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "reading omitted table {} from live destination scheduler database {}",
            self.table,
            self.path.display()
        )
    }
}

impl std::error::Error for LiveDestinationCatalogAccess {}

pub fn error_has_live_destination_catalog_access(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<LiveDestinationCatalogAccess>()
        .is_some()
}

fn create_bundle_table(
    connection: &Connection,
    name: &str,
    table: &BundleTable,
) -> anyhow::Result<()> {
    let columns = table
        .columns
        .iter()
        .map(|column| {
            let mut sql = format!(
                "{} {}",
                quote_identifier(&column.name),
                sqlite_affinity(&column.declared_type)
            );
            if column.primary_key {
                sql.push_str(" PRIMARY KEY");
            }
            if column.not_null {
                sql.push_str(" NOT NULL");
            }
            sql
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE TABLE {} ({columns})",
        quote_identifier(name)
    ))?;
    Ok(())
}

fn create_empty_table_from_template(
    destination: &Connection,
    template: &Connection,
    name: &str,
) -> anyhow::Result<()> {
    let sql: String = template.query_row(
        "SELECT sql FROM sqlite_master WHERE type='table' AND lower(name)=lower(?1)",
        [name],
        |row| row.get(0),
    )?;
    destination.execute_batch(&sql)?;
    Ok(())
}

fn insert_bundle_rows(
    connection: &Connection,
    name: &str,
    table: &BundleTable,
) -> anyhow::Result<()> {
    let columns = table
        .columns
        .iter()
        .map(|column| quote_identifier(&column.name))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = (1..=table.columns.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "INSERT INTO {} ({columns}) VALUES ({placeholders})",
        quote_identifier(name)
    );
    let mut statement = connection.prepare(&sql)?;
    for row in &table.rows {
        let values = row
            .values
            .iter()
            .map(wire_to_sqlite)
            .collect::<anyhow::Result<Vec<_>>>()?;
        statement.execute(params_from_iter(values))?;
    }
    Ok(())
}

fn wire_to_sqlite(value: &WireValue) -> anyhow::Result<Value> {
    Ok(match value.kind {
        WireValueKind::Null => Value::Null,
        WireValueKind::Integer => Value::Integer(
            value
                .value
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("integer wire value is empty"))?
                .parse()?,
        ),
        WireValueKind::Real => Value::Real(
            value
                .value
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("real wire value is empty"))?
                .parse()?,
        ),
        WireValueKind::Text => Value::Text(value.value.clone().unwrap_or_default()),
        WireValueKind::Blob => Value::Blob(
            base64::engine::general_purpose::STANDARD.decode(
                value
                    .value
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("blob wire value is empty"))?,
            )?,
        ),
    })
}

pub fn export_bundle(
    connection: &Connection,
    catalog_id: &str,
    operation: SyncOperation,
    reviewed_only: bool,
    include_thumbnails: bool,
    optional: OptionalTables,
) -> anyhow::Result<CatalogBundle> {
    let schema_version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    anyhow::ensure!(
        schema_version >= 22,
        "Target Scheduler schema 22 or newer is required"
    );
    let mut tables = BTreeMap::new();
    let mut row_count = 0usize;
    for name in allowed_tables(operation) {
        // Thumbnails are optional payload, not identity: the receiver's
        // materializer creates an empty imagedata table and the merge is
        // additive, so omitting them only skips copying blobs.
        if *name == "imagedata" && !include_thumbnails {
            continue;
        }
        // Only acquiredimage narrows: reviewed_only means "the rows I have
        // actually graded". project and target ride along whole because the
        // grade read joins against them.
        // A planning export carries only the templates its plans use: a
        // rig's N.I.N.A. lists every template it is given, and a template a
        // catalog made for imported frames would only add clutter there.
        let where_clause = if operation == SyncOperation::PushGrades
            && reviewed_only
            && *name == "acquiredimage"
        {
            Some("gradingStatus <> 0")
        } else if operation == SyncOperation::PushPlanning && *name == "exposuretemplate" {
            Some("Id IN (SELECT exposureTemplateId FROM exposureplan)")
        } else {
            None
        };
        let mut table = read_bundle_table(connection, name, where_clause)?;
        if *name == "acquiredimage" {
            send_source_file_names(connection, &mut table)?;
        }
        // Bound the export the same way we bound an import. A merge pulls
        // every acquiredimage row and every imagedata blob, so an unbounded
        // build is how the server runs itself out of memory answering one
        // request.
        row_count = row_count.saturating_add(table.rows.len());
        anyhow::ensure!(
            row_count <= MAX_BUNDLE_ROWS,
            "this database exceeds the {MAX_BUNDLE_ROWS} row export limit; \
             narrow the operation or sync in smaller pieces"
        );
        tables.insert((*name).to_string(), table);
    }
    for name in optional_tables(operation) {
        if !optional.includes(name) {
            continue;
        }
        let present: bool = connection.query_row(
            "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get(0),
        )?;
        if !present {
            continue;
        }
        let table = if *name == PROJECT_TOMBSTONES_TABLE {
            // Deletions and their Allow again, so a receiver follows both.
            // A receiver matches projects by GUID, so a row without a
            // valid UUID tells it nothing.
            let mut table = read_bundle_columns(
                connection,
                name,
                Some(PROJECT_TOMBSTONE_COLUMNS),
                Some("project_guid IS NOT NULL"),
            )?;
            let guid = table
                .columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case("project_guid"));
            table.rows.retain(|row| {
                guid.and_then(|guid| row.values[guid].value.as_deref())
                    .is_some_and(|value| Uuid::parse_str(value.trim()).is_ok())
            });
            table
        } else if *name == TEMPLATE_TOMBSTONES_TABLE {
            // A receiver matches templates by GUID, and the table stores
            // only UUIDs; the filter guards a hand-edited row. A template
            // made again with the GUID (activation can) is not deleted.
            let standing = format!(
                "template_guid IS NOT NULL AND {}",
                psf_guard_frames::commands::template_removal::STANDING
            );
            let mut table = read_bundle_columns(
                connection,
                name,
                Some(TEMPLATE_TOMBSTONE_COLUMNS),
                Some(&standing),
            )?;
            let guid = table
                .columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case("template_guid"));
            table.rows.retain(|row| {
                guid.and_then(|guid| row.values[guid].value.as_deref())
                    .is_some_and(|value| Uuid::parse_str(value.trim()).is_ok())
            });
            table
        } else {
            read_bundle_table(connection, name, None)?
        };
        row_count = row_count.saturating_add(table.rows.len());
        anyhow::ensure!(
            row_count <= MAX_BUNDLE_ROWS,
            "this database exceeds the {MAX_BUNDLE_ROWS} row export limit; \
             narrow the operation or sync in smaller pieces"
        );
        tables.insert((*name).to_string(), table);
    }
    let mut bundle = CatalogBundle {
        protocol_version: PROTOCOL_VERSION,
        bundle_id: Uuid::new_v4().to_string(),
        created_at_utc: Utc::now().to_rfc3339_opts(SecondsFormat::AutoSi, true),
        operation,
        source: CatalogIdentity {
            id: catalog_id.to_string(),
            product: "PSF Guard / N.I.N.A. Target Scheduler".into(),
            product_version: psf_guard_core::VERSION.into(),
            schema_version,
        },
        tables,
        payload_sha256: None,
    };
    seal(&mut bundle)?;
    Ok(bundle)
}

/// Set the bundle's payload digest over its current contents.
pub fn seal(bundle: &mut CatalogBundle) -> anyhow::Result<()> {
    bundle.payload_sha256 = None;
    let payload = serde_json::to_vec(&*bundle)?;
    bundle.payload_sha256 = Some(digest_hex(&payload));
    Ok(())
}

/// A light this catalog moved to a renamed file goes out under the name it
/// had before, which is what a peer's own copy of the file has (#1020).
fn send_source_file_names(connection: &Connection, table: &mut BundleTable) -> anyhow::Result<()> {
    let renamed = psf_guard_frames::renamed_lights::renamed(connection)?;
    if renamed.is_empty() {
        return Ok(());
    }
    let position = |wanted: &str| {
        table
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(wanted))
    };
    let (Some(guid), Some(metadata)) = (position("guid"), position("metadata")) else {
        return Ok(());
    };
    for row in &mut table.rows {
        let Some(renamed) = row.values[guid]
            .value
            .as_deref()
            .and_then(|guid| renamed.get(guid))
        else {
            continue;
        };
        if let Some(sent) = row.values[metadata].value.as_deref()
            && let Some(source) =
                psf_guard_frames::renamed_lights::exported_metadata(connection, renamed, sent)?
        {
            row.values[metadata].value = Some(source);
        }
    }
    Ok(())
}

fn read_bundle_table(
    connection: &Connection,
    name: &str,
    where_clause: Option<&str>,
) -> anyhow::Result<BundleTable> {
    read_bundle_columns(connection, name, None, where_clause)
}

/// Read a table into a bundle, keeping only the named columns when `only`
/// is set.
fn read_bundle_columns(
    connection: &Connection,
    name: &str,
    only: Option<&[&str]>,
    where_clause: Option<&str>,
) -> anyhow::Result<BundleTable> {
    let mut schema_statement =
        connection.prepare(&format!("PRAGMA table_info({})", quote_identifier(name)))?;
    let columns = schema_statement
        .query_map([], |row| {
            Ok(BundleColumn {
                name: row.get(1)?,
                declared_type: row.get(2)?,
                not_null: row.get::<_, i64>(3)? != 0,
                primary_key: row.get::<_, i64>(5)? != 0,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|column: &BundleColumn| {
            only.is_none_or(|only| {
                only.iter()
                    .any(|wanted| column.name.eq_ignore_ascii_case(wanted))
            })
        })
        .collect::<Vec<_>>();
    anyhow::ensure!(!columns.is_empty(), "table {name} is missing");
    let select = columns
        .iter()
        .map(|column| quote_identifier(&column.name))
        .collect::<Vec<_>>()
        .join(", ");
    let order = columns
        .iter()
        .find(|column| column.name.eq_ignore_ascii_case("Id"))
        .map(|column| format!(" ORDER BY {}", quote_identifier(&column.name)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT {select} FROM {}{}{}",
        quote_identifier(name),
        where_clause
            .map(|clause| format!(" WHERE {clause}"))
            .unwrap_or_default(),
        order
    );
    let mut statement = connection.prepare(&sql)?;
    let column_count = columns.len();
    let rows = statement
        .query_map([], |row| {
            let mut values = Vec::with_capacity(column_count);
            for index in 0..column_count {
                values.push(sqlite_to_wire(row.get_ref(index)?));
            }
            Ok(BundleRow { values })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(BundleTable { columns, rows })
}

fn sqlite_to_wire(value: ValueRef<'_>) -> WireValue {
    let (kind, value) = match value {
        ValueRef::Null => (WireValueKind::Null, None),
        ValueRef::Integer(value) => (WireValueKind::Integer, Some(value.to_string())),
        ValueRef::Real(value) => (WireValueKind::Real, Some(value.to_string())),
        ValueRef::Text(value) => (
            WireValueKind::Text,
            Some(String::from_utf8_lossy(value).into_owned()),
        ),
        ValueRef::Blob(value) => (
            WireValueKind::Blob,
            Some(base64::engine::general_purpose::STANDARD.encode(value)),
        ),
    };
    WireValue { kind, value }
}

/// Tables a bundle may carry for this operation beyond `allowed_tables`.
/// A bundle from a client is accepted with any of them: a receiver that
/// reads project tombstones deletes only projects with nothing captured in
/// its catalog, so they are safe for a merge and a planning push alike.
pub fn optional_tables(operation: SyncOperation) -> &'static [&'static str] {
    match operation {
        SyncOperation::Merge => OPTIONAL_MERGE_TABLES,
        SyncOperation::PushPlanning => OPTIONAL_PLANNING_TABLES,
        SyncOperation::PushGrades => &[],
    }
}

fn allowed_tables(operation: SyncOperation) -> &'static [&'static str] {
    match operation {
        SyncOperation::Merge => MERGE_TABLES,
        SyncOperation::PushPlanning => PLANNING_TABLES,
        SyncOperation::PushGrades => GRADE_TABLES,
    }
}

/// Tables without which the operation is a silent no-op. Anything else in
/// `allowed_tables` may be omitted; the materializer creates it empty from the
/// destination schema, and the sync engine then finds nothing to do.
pub fn required_tables(operation: SyncOperation) -> &'static [&'static str] {
    match operation {
        SyncOperation::Merge => &["project", "target", "acquiredimage"],
        SyncOperation::PushPlanning => &["project", "target", "exposureplan"],
        SyncOperation::PushGrades => GRADE_TABLES,
    }
}

fn sqlite_affinity(declared_type: &str) -> &'static str {
    let upper = declared_type.to_ascii_uppercase();
    if upper.contains("INT") {
        "INTEGER"
    } else if upper.contains("CHAR") || upper.contains("CLOB") || upper.contains("TEXT") {
        "TEXT"
    } else if upper.contains("BLOB") || upper.is_empty() {
        "BLOB"
    } else if upper.contains("REAL") || upper.contains("FLOA") || upper.contains("DOUB") {
        "REAL"
    } else {
        "NUMERIC"
    }
}

pub fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn quote_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

pub fn digest_hex(value: &[u8]) -> String {
    use std::fmt::Write as _;

    let digest = Sha256::digest(value);
    let mut result = String::with_capacity(64);
    for byte in digest {
        write!(&mut result, "{byte:02x}").expect("writing to a String cannot fail");
    }
    result
}

/// Refuses a request made with another sync protocol version.
pub fn require_protocol(version: u32) -> Result<(), AppError> {
    if version == PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(AppError::BadRequest(format!(
            "unsupported sync protocol version {version}"
        )))
    }
}
