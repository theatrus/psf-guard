use super::*;
use rusqlite::backup::{Backup, StepResult};
use tempfile::NamedTempFile;

const APPLICATION_ID: i32 = 0x50474d44;
const SCHEMA_VERSION: i32 = 41;

impl MetaStore {
    /// Publish a complete database at a new path. Never adopt an existing empty
    /// file, TS catalog, or another store. The parent directory must exist.
    pub fn create(path: &Path) -> Result<Self, Error> {
        let file = staging(path)?;
        let mut conn = Connection::open(file.path())?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1), instance_id TEXT NOT NULL);
             CREATE TABLE global_project(id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0));
             CREATE TABLE rig(id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0));
             CREATE TABLE catalog(id TEXT PRIMARY KEY NOT NULL, origin_instance_id TEXT NOT NULL);
             CREATE TABLE project_catalog(
                catalog_id TEXT NOT NULL REFERENCES catalog(id),
                source_project_guid TEXT NOT NULL,
                project_id TEXT NOT NULL REFERENCES global_project(id),
                PRIMARY KEY(catalog_id,source_project_guid));
             CREATE INDEX project_catalog_project ON project_catalog(project_id);"
        )?;
        tx.execute(
            "INSERT INTO meta VALUES(1,?1)",
            [Uuid::new_v4().to_string()],
        )?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        create_configuration_tables(&tx)?;
        create_project_tables(&tx)?;
        create_catalog_mapping_tables(&tx)?;
        create_catalog_rig_table(&tx)?;
        create_rig_profile_table(&tx)?;
        create_framing_draft_table(&tx)?;
        create_plan_draft_table(&tx)?;
        create_activation_table(&tx)?;
        create_inbox_tables(&tx)?;
        super::client::create_tables(&tx)?;
        create_contact_table(&tx)?;
        super::templates::create_table(&tx)?;
        super::program_issue::create_table(&tx)?;
        super::allocation::create_table(&tx)?;
        create_execution_start(&tx)?;
        super::equipment_report::create_table(&tx)?;
        super::workload::create_tables(&tx)?;
        super::preferences::create_table(&tx)?;
        super::site_profile::create_table(&tx)?;
        super::operation_inbox::create_tables(&tx)?;
        super::collaboration::create_tables(&tx)?;
        super::collaboration_connection::create_table(&tx)?;
        super::collaboration_connection::create_automation_table(&tx)?;
        super::collaboration_connection::create_pending_night_table(&tx)?;
        super::draft_import::create_table(&tx)?;
        super::transfer::create_table(&tx)?;
        super::transfer::create_delivery_table(&tx)?;
        super::night_availability::create_tables(&tx)?;
        super::site_forecast::create_tables(&tx)?;
        super::night_override::create_tables(&tx)?;
        super::weather::create_tables(&tx)?;
        super::night_forecast::create_table(&tx)?;
        super::moonlight::create_table(&tx)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
        conn.close().map_err(|(_, error)| Error::Sqlite(error))?;
        publish(file, path)?;
        Self::open(path)
    }

    /// Open only a recognized existing store. Future schema versions are not
    /// rewritten or opened with downgraded semantics.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let mut conn = connect(path, false)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let instance_id = validate(&tx)?;
        let version: i32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version < SCHEMA_VERSION {
            if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
                return Err(Error::CorruptDatabase);
            }
            if version == 1 {
                create_configuration_tables(&tx)?;
            }
            if version < 3 {
                create_project_tables(&tx)?;
            }
            if version < 4 {
                create_catalog_mapping_tables(&tx)?;
            }
            if version < 5 {
                create_catalog_rig_table(&tx)?;
            }
            if version < 6 {
                create_rig_profile_table(&tx)?;
            }
            if version < 7 {
                create_framing_draft_table(&tx)?;
            }
            if version < 8 {
                create_plan_draft_table(&tx)?;
            }
            if version < 9 {
                create_activation_table(&tx)?;
            }
            if version < 10 {
                create_inbox_tables(&tx)?;
            }
            if version < 11 {
                super::client::create_tables(&tx)?;
            }
            if version < 12 {
                create_contact_table(&tx)?;
            }
            if version < 13 {
                super::templates::create_table(&tx)?;
            }
            if version < 14 {
                super::program_issue::create_table(&tx)?;
            }
            if version < 15 {
                super::allocation::create_table(&tx)?;
            }
            if version < 16 {
                create_execution_start(&tx)?;
            }
            if version < 17 {
                super::equipment_report::create_table(&tx)?;
            }
            if version < 18 {
                super::workload::create_tables(&tx)?;
            }
            if version < 19 {
                super::preferences::create_table(&tx)?;
            }
            if version < 21 {
                super::site_profile::create_table(&tx)?;
            }
            if version < 22 {
                super::operation_inbox::create_tables(&tx)?;
            }
            if version < 23 {
                super::collaboration::create_tables(&tx)?;
            }
            if version < 24 {
                super::collaboration_connection::create_table(&tx)?;
            }
            if version < 26 {
                super::draft_import::create_table(&tx)?;
                super::draft_import::backfill(&tx)?;
            }
            if version < 27 {
                super::collaboration_connection::create_automation_table(&tx)?;
            }
            if version < 28 {
                super::collaboration_connection::create_pending_night_table(&tx)?;
                super::collaboration::create_report_index(&tx)?;
            }
            if version < 29 {
                // Mosaic grids become the panels they make, each in place.
                super::framing::migrate_grids_to_panels(&tx)?;
            }
            // Schema 30 lets a locked panel carry the geometry its frames
            // were shot with, an optional field older drafts read without:
            // nothing to rewrite. The bump keeps a build that cannot read
            // the field from opening a store that may hold it.
            if version < 31 {
                super::transfer::create_table(&tx)?;
            }
            if version < 32 {
                super::transfer::create_delivery_table(&tx)?;
            }
            if version < 33 {
                super::night_availability::create_tables(&tx)?;
            }
            // Schema 34 adds a site's forecast settings, an optional field
            // older payloads read without, and its stored forecast.
            if version < 34 {
                super::site_forecast::create_tables(&tx)?;
            }
            // Schema 35 adds a Director rig's night overrides, and two
            // optional fields older payloads read without: a site's time
            // zone and a rig's mode.
            if version < 35 {
                super::night_override::create_tables(&tx)?;
            }
            // Schema 36 adds optional site dew limits and hourly temperature,
            // dew point and humidity. Existing payloads need no rewrite. The
            // version prevents older builds from opening newer payloads.
            // Schema 37 stores rig/profile weather reports separately from forecasts.
            if version < 37 {
                super::weather::create_tables(&tx)?;
            }
            // Schema 38 adds an optional fingerprint of each activated rig's
            // planning rows to activation payloads. Existing payloads need no
            // rewrite; the version keeps older builds, whose payloads deny
            // unknown fields, from opening newer records.
            // Schema 39 adds an optional name to a framing's panels and an
            // optional name pattern to its layout. Existing payloads need
            // no rewrite; the version keeps older builds, whose layouts
            // deny unknown fields, from opening a store that may hold them.
            // Schema 40 saves each rig's night forecast for the night's
            // review.
            if version < 40 {
                super::night_forecast::create_table(&tx)?;
            }
            // Schema 41 saves how each rig's filters respond to moonlight,
            // and adds an optional moonlight limit to templates, plans and
            // activations. Existing payloads need no rewrite; the version
            // keeps older builds, whose payloads deny unknown fields, from
            // opening a store that may hold one.
            if version < 41 {
                super::moonlight::create_table(&tx)?;
            }
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        tx.commit()?;
        conn.pragma_update(None, "foreign_keys", true)?;
        let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        if mode != "wal" {
            return Err(Error::InvalidInput);
        }
        conn.pragma_update(None, "synchronous", "FULL")?;
        Ok(Self {
            connection: conn,
            instance_id,
            liveness_rows: 0,
            liveness: None,
        })
    }

    /// A second connection to an open store for reads only, so readers run
    /// beside the writer instead of behind it (the store is in WAL mode).
    /// SQLite refuses every write on it. The schema must already be current:
    /// migration belongs to [`MetaStore::open`].
    pub fn open_reader(path: &Path) -> Result<Self, Error> {
        // Read-write flags: a WAL reader still needs the shared-memory index.
        let conn = connect(path, false)?;
        let instance_id = validate(&conn)?;
        let version: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version != SCHEMA_VERSION {
            return Err(Error::UnsupportedSchema);
        }
        conn.pragma_update(None, "query_only", true)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        Ok(Self {
            connection: conn,
            instance_id,
            liveness_rows: 0,
            liveness: None,
        })
    }

    /// Consistent snapshot, including committed WAL pages. Never copy the live
    /// SQLite file directly. The destination must be new, even for a retry.
    pub fn backup(&self, destination: &Path) -> Result<(), Error> {
        snapshot(&self.connection, destination)
    }

    /// Restore to a new path only; replacing a live coordinator is not supported.
    /// Preserve instance identity, so this copy must not run beside its source as
    /// an independent coordinator. Catalog files are not part of this backup.
    pub fn restore(source: &Path, destination: &Path) -> Result<(), Error> {
        let conn = connect(source, true)?;
        snapshot(&conn, destination)
    }
}

fn connect(path: &Path, read_only: bool) -> Result<Connection, Error> {
    if path.as_os_str().is_empty() || path == Path::new(":memory:") {
        return Err(Error::InvalidInput);
    }
    let flags = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let conn = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(conn)
}

fn create_execution_start(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch("CREATE TABLE execution_start(rig_id TEXT PRIMARY KEY NOT NULL REFERENCES execution_allocation(rig_id), allocation_id TEXT UNIQUE NOT NULL, ledger_id TEXT UNIQUE NOT NULL, started_at_ms INTEGER NOT NULL);")?;
    Ok(())
}

fn validate(conn: &Connection) -> Result<Uuid, Error> {
    let app: i32 = conn.pragma_query_value(None, "application_id", |row| row.get(0))?;
    if app != APPLICATION_ID {
        return Err(Error::ForeignDatabase);
    }
    let version: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if !(1..=SCHEMA_VERSION).contains(&version) {
        return Err(Error::UnsupportedSchema);
    }
    for sql in [
        "SELECT id,name,revision FROM global_project LIMIT 0",
        "SELECT id,name,revision FROM rig LIMIT 0",
        "SELECT id,origin_instance_id FROM catalog LIMIT 0",
        "SELECT project_id,catalog_id,source_project_guid FROM project_catalog LIMIT 0",
    ] {
        conn.prepare(sql).map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 2 {
        for sql in [
            "SELECT id,name,revision FROM site LIMIT 0",
            "SELECT id,site_id,payload FROM site_snapshot LIMIT 0",
            "SELECT id,rig_id,site_snapshot_id,payload FROM rig_setup LIMIT 0",
        ] {
            conn.prepare(sql).map_err(|_| Error::CorruptDatabase)?;
        }
    }
    if version >= 3 {
        for sql in [
            "SELECT id,project_id,payload FROM project_intent LIMIT 0",
            "SELECT intent_id,setup_id FROM project_intent_setup LIMIT 0",
        ] {
            conn.prepare(sql).map_err(|_| Error::CorruptDatabase)?;
        }
    }
    if version >= 4 {
        for sql in [
            "SELECT catalog_id,source_profile_id,rig_id FROM catalog_profile LIMIT 0",
            "SELECT catalog_id,source_project_guid,source_profile_id FROM project_profile LIMIT 0",
        ] {
            conn.prepare(sql).map_err(|_| Error::CorruptDatabase)?;
        }
    }
    if version >= 5 {
        conn.prepare("SELECT catalog_id,rig_id FROM catalog_rig LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 6 {
        conn.prepare("SELECT rig_id,revision,payload FROM rig_profile LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 7 {
        conn.prepare("SELECT project_id,revision,payload FROM framing_draft LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 8 {
        conn.prepare("SELECT project_id,revision,payload FROM plan_draft LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 9 {
        conn.prepare("SELECT project_id,revision,payload FROM activation LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 10 {
        for sql in [
            "SELECT ledger_id,sequence,rig_id,goal_id,capture_id,state,payload,received_at_ms FROM rig_event LIMIT 0",
            "SELECT ledger_id,rig_id,highest_contiguous,highest_seen,last_checkin_ms FROM rig_feed LIMIT 0",
            "SELECT rig_id,session_id,reported_at_ms,payload,received_at_ms FROM rig_status LIMIT 0",
        ] {
            conn.prepare(sql).map_err(|_| Error::CorruptDatabase)?;
        }
    }
    if version >= 11 {
        for sql in [
            "SELECT token_hash,catalog_id,rig_id,expires_at_ms FROM director_pairing LIMIT 0",
            "SELECT id,catalog_id,rig_id,profile_id,name,token_hash,created_at_ms FROM director_client LIMIT 0",
        ] {
            conn.prepare(sql).map_err(|_| Error::CorruptDatabase)?;
        }
    }
    if version >= 12 {
        conn.prepare("SELECT rig_id,kind,at_ms,detail FROM rig_contact LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 14 {
        conn.prepare("SELECT rig_id,catalog_id,fingerprint,id,issued_at_ms,expires_at_ms FROM program_issue LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 15 {
        conn.prepare("SELECT rig_id,allocation_id,payload FROM execution_allocation LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 16 {
        conn.prepare(
            "SELECT rig_id,allocation_id,ledger_id,started_at_ms FROM execution_start LIMIT 0",
        )
        .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 17 {
        conn.prepare("SELECT client_id,report_id,payload FROM equipment_report LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 18 {
        // Workload history is authority, not a disposable cache.
        for sql in [
            "SELECT rig_id,payload FROM workload_policy LIMIT 0",
            "SELECT allocation_id,rig_id,payload FROM workload_history LIMIT 0",
            "SELECT rig_id,goal_id,initial_limit,spent FROM workload_budget LIMIT 0",
        ] {
            conn.prepare(sql).map_err(|_| Error::CorruptDatabase)?;
        }
    }
    if version >= 21 {
        conn.prepare("SELECT site_id,revision,payload FROM site_profile LIMIT 0")
            .map_err(|_| Error::CorruptDatabase)?;
    }
    if version >= 22 {
        for sql in [
            "SELECT ledger_id,rig_id,identity,highest_contiguous,last_checkin_ms FROM rig_operation_feed LIMIT 0",
            "SELECT ledger_id,sequence,rig_id,completed,payload,received_at_ms FROM rig_operation_event LIMIT 0",
        ] {
            conn.prepare(sql).map_err(|_| Error::CorruptDatabase)?;
        }
    }
    if version >= 23 {
        super::collaboration::validate_tables(conn)?;
    }
    if version >= 24 {
        super::collaboration_connection::validate_table(conn)?;
    }
    if version >= 26 {
        super::draft_import::validate_table(conn)?;
    }
    if version >= 27 {
        super::collaboration_connection::validate_automation_table(conn)?;
    }
    if version >= 28 {
        super::collaboration_connection::validate_pending_night_table(conn)?;
    }
    if version >= 31 {
        super::transfer::validate_tables(conn)?;
    }
    if version >= 32 {
        super::transfer::validate_delivery_table(conn)?;
    }
    if version >= 33 {
        super::night_availability::validate_tables(conn)?;
    }
    if version >= 34 {
        super::site_forecast::validate_tables(conn)?;
    }
    if version >= 35 {
        super::night_override::validate_tables(conn)?;
    }
    if version >= 37 {
        super::weather::validate_tables(conn)?;
    }
    if version >= 40 {
        super::night_forecast::validate_table(conn)?;
    }
    if version >= 41 {
        super::moonlight::validate_table(conn)?;
    }
    let id: String = conn.query_row(
        "SELECT instance_id FROM meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?;
    parse_id(&id)
}

fn create_configuration_tables(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE site(id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0));
         CREATE TABLE site_snapshot(id TEXT PRIMARY KEY NOT NULL, site_id TEXT NOT NULL REFERENCES site(id), payload TEXT NOT NULL);
         CREATE INDEX site_snapshot_site ON site_snapshot(site_id,id);
         CREATE TABLE rig_setup(id TEXT PRIMARY KEY NOT NULL, rig_id TEXT NOT NULL REFERENCES rig(id), site_snapshot_id TEXT NOT NULL REFERENCES site_snapshot(id), payload TEXT NOT NULL);
         CREATE INDEX rig_setup_rig ON rig_setup(rig_id,id);"
    )?;
    Ok(())
}

fn create_project_tables(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE project_intent(id TEXT PRIMARY KEY NOT NULL, project_id TEXT NOT NULL REFERENCES global_project(id), payload TEXT NOT NULL);
         CREATE INDEX project_intent_project ON project_intent(project_id,id);
         CREATE TABLE project_intent_setup(intent_id TEXT NOT NULL REFERENCES project_intent(id), setup_id TEXT NOT NULL REFERENCES rig_setup(id), PRIMARY KEY(intent_id,setup_id));"
    )?;
    Ok(())
}

fn create_catalog_mapping_tables(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE catalog_profile(
            catalog_id TEXT NOT NULL REFERENCES catalog(id),
            source_profile_id TEXT NOT NULL,
            rig_id TEXT NOT NULL REFERENCES rig(id),
            PRIMARY KEY(catalog_id,source_profile_id));
         CREATE INDEX catalog_profile_rig ON catalog_profile(rig_id,catalog_id);
         CREATE TABLE project_profile(
            catalog_id TEXT NOT NULL,
            source_project_guid TEXT NOT NULL,
            source_profile_id TEXT NOT NULL,
            PRIMARY KEY(catalog_id,source_project_guid),
            FOREIGN KEY(catalog_id,source_project_guid) REFERENCES project_catalog(catalog_id,source_project_guid),
            FOREIGN KEY(catalog_id,source_profile_id) REFERENCES catalog_profile(catalog_id,source_profile_id));"
    )?;
    Ok(())
}

fn create_catalog_rig_table(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE catalog_rig(
            catalog_id TEXT PRIMARY KEY NOT NULL REFERENCES catalog(id),
            rig_id TEXT UNIQUE NOT NULL REFERENCES rig(id));",
    )?;
    Ok(())
}

fn create_rig_profile_table(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE rig_profile(
            rig_id TEXT PRIMARY KEY NOT NULL REFERENCES rig(id),
            revision INTEGER NOT NULL CHECK(revision>0),
            payload TEXT NOT NULL);",
    )?;
    Ok(())
}

fn create_framing_draft_table(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE framing_draft(
            project_id TEXT PRIMARY KEY NOT NULL REFERENCES global_project(id),
            revision INTEGER NOT NULL CHECK(revision>0),
            payload TEXT NOT NULL);",
    )?;
    Ok(())
}

fn create_plan_draft_table(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE plan_draft(
            project_id TEXT PRIMARY KEY NOT NULL REFERENCES global_project(id),
            revision INTEGER NOT NULL CHECK(revision>0),
            payload TEXT NOT NULL);",
    )?;
    Ok(())
}

fn create_activation_table(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE activation(
            project_id TEXT PRIMARY KEY NOT NULL REFERENCES global_project(id),
            revision INTEGER NOT NULL CHECK(revision>0),
            payload TEXT NOT NULL);",
    )?;
    Ok(())
}

fn create_inbox_tables(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE rig_event(
            ledger_id TEXT NOT NULL,
            sequence INTEGER NOT NULL CHECK(sequence>0),
            rig_id TEXT NOT NULL REFERENCES rig(id),
            goal_id TEXT NOT NULL,
            capture_id TEXT NOT NULL,
            state TEXT NOT NULL,
            payload TEXT NOT NULL,
            received_at_ms INTEGER NOT NULL,
            PRIMARY KEY(ledger_id, sequence));
         CREATE INDEX rig_event_goal ON rig_event(rig_id, goal_id, state);
         CREATE TABLE rig_feed(
            ledger_id TEXT PRIMARY KEY NOT NULL,
            rig_id TEXT NOT NULL REFERENCES rig(id),
            highest_contiguous INTEGER NOT NULL,
            highest_seen INTEGER NOT NULL,
            last_checkin_ms INTEGER NOT NULL);
         CREATE TABLE rig_status(
            rig_id TEXT PRIMARY KEY NOT NULL REFERENCES rig(id),
            session_id TEXT NOT NULL,
            reported_at_ms INTEGER NOT NULL,
            payload TEXT NOT NULL,
            received_at_ms INTEGER NOT NULL);",
    )?;
    Ok(())
}

/// The last time a rig's plugin reached this coordinator, by kind of call.
/// One row per rig and kind, overwritten on each call: connectivity input,
/// not evidence, so nothing here is kept as history.
fn create_contact_table(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE rig_contact(
            rig_id TEXT NOT NULL REFERENCES rig(id),
            kind TEXT NOT NULL,
            at_ms INTEGER NOT NULL,
            detail TEXT,
            PRIMARY KEY(rig_id, kind));",
    )?;
    Ok(())
}

fn staging(destination: &Path) -> Result<NamedTempFile, Error> {
    if destination.as_os_str().is_empty()
        || destination == Path::new(":memory:")
        || destination.file_name().is_none()
    {
        return Err(Error::InvalidInput);
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(NamedTempFile::new_in(parent)?)
}
fn publish(file: NamedTempFile, path: &Path) -> Result<(), Error> {
    file.as_file().sync_all()?;
    file.persist_noclobber(path)
        .map_err(|error| Error::Io(error.error))?;
    Ok(())
}
fn snapshot(source: &Connection, destination: &Path) -> Result<(), Error> {
    let file = staging(destination)?;
    let mut target = Connection::open(file.path())?;
    // Pin the source snapshot before copying. Do not retry Busy indefinitely or
    // chase an active writer by restarting the backup on each page batch.
    let tx = super::Snapshot::begin(source)?;
    validate(&tx)?;
    let backup = Backup::new(&tx, &mut target)?;
    match backup.step(-1)? {
        StepResult::Done => {}
        _ => return Err(Error::Conflict),
    }
    drop(backup);
    tx.end()?;
    validate(&target)?;
    let check: String = target.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if check != "ok" {
        return Err(Error::CorruptDatabase);
    }
    if target.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(Error::CorruptDatabase);
    }
    target.pragma_update(None, "journal_mode", "DELETE")?;
    target.close().map_err(|(_, error)| Error::Sqlite(error))?;
    publish(file, destination)
}
