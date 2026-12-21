//! How PSF Guard opens a catalog's Target Scheduler database: the flags,
//! the lock-wait policy, the page cache, and the upgrade of PSF Guard's own
//! tables on open.

use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::Duration;

/// Flags used to (re)open a writable scheduler database connection. `NO_MUTEX`
/// because we serialize access ourselves with `Mutex<Connection>`; no `CREATE`
/// so a vanished path errors instead of leaving a junk empty database behind.
pub fn db_open_flags() -> OpenFlags {
    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX
}

/// Flags for a read-only scheduler database connection.
pub fn db_read_only_flags() -> OpenFlags {
    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX
}

/// How long a connection waits on SQLITE_BUSY before giving up. A catalog on
/// a local disk uses the write-ahead log, where only writers wait for each
/// other. One on a network share keeps the rollback journal
/// ([`crate::catalog_journal`]): there a write (grade update) needs the
/// exclusive lock at commit and conflicts with any in-flight read on ANOTHER
/// connection. We create that contention OURSELVES: the background file-check
/// refresh runs on its own dedicated connection (so its slow queries never
/// hold the request mutex), and each of its streaming reads holds a shared
/// lock for the statement's duration — 30-80s per project on an SMB-mounted
/// DB. Without a busy handler, a grade written during a refresh surfaces
/// instantly as "database is locked" → HTTP 500; with one, the writer waits
/// out the current refresh statement and wins the gap between statements.
/// Sized to cover the worst observed single-query duration. Only PSF Guard
/// opens its catalogs; N.I.N.A. reaches them through the Sync plugin.
///
/// The wait only helps a transaction that asks for the write lock before it
/// reads. One that reads and then writes cannot wait: while another
/// connection (a background pass, N.I.N.A.) holds the write lock, SQLite
/// refuses the upgrade at once with "database is locked", because waiting
/// could deadlock. So a transaction that reads before it writes begins
/// `TransactionBehavior::Immediate`.
pub const SCHEDULER_BUSY_TIMEOUT: Duration = Duration::from_secs(60);

/// Apply the server's lock-wait policy to a scheduler database connection.
///
/// Most connections come from [`open_scheduler_connection`]. Short-lived
/// connections that need different flags, such as the read-only source and
/// writable destination used by scheduler sync, must call this immediately
/// after opening so they do not fail instantly on ordinary SQLite contention.
pub fn configure_scheduler_busy_timeout(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(SCHEDULER_BUSY_TIMEOUT)
}

/// Open a scheduler connection with caller-selected access flags and the
/// server's shared lock-wait policy.
///
/// Use this for short-lived catalog connections that cannot use
/// [`open_scheduler_connection`], which chooses writable access with a
/// read-only fallback and runs PSF Guard schema upgrades.
pub fn open_scheduler_connection_with_flags(
    path: impl AsRef<Path>,
    flags: OpenFlags,
) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(path, flags)?;
    configure_scheduler_busy_timeout(&conn)?;
    Ok(conn)
}

/// Pages SQLite keeps in memory for the long-lived catalog connection, in
/// KiB. The default two megabytes hold a few hundred pages; the image table
/// of a twelve-thousand-frame catalog is 3,700, so a query that reads frame
/// metadata evicted it all and the next query read it again, page by page,
/// from a network share. Thirty-two megabytes hold such a catalog's rows and
/// indexes whole, and the cache stays valid until the file changes.
///
/// Only the long-lived connection gets this. Setting it reads the schema
/// page, which takes a shared lock, and the short-lived snapshot connections
/// must be able to open a locked file without waiting.
const SCHEDULER_PAGE_CACHE_KIB: i64 = 32 * 1024;

fn configure_scheduler_page_cache(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "cache_size", -SCHEDULER_PAGE_CACHE_KIB)
}

/// The usual way to open a scheduler DB connection in the server: flags above
/// plus the shared busy timeout. Every long-lived open site (initial, both
/// reopen paths, the refresh connection) must go through here so none silently
/// loses the busy handler.
pub fn open_scheduler_connection(path: &str) -> rusqlite::Result<Connection> {
    let conn = match Connection::open_with_flags(path, db_open_flags()) {
        Ok(conn) => conn,
        Err(read_write_error) => {
            // `SQLITE_OPEN_READWRITE` does not fall back by itself. Without
            // this retry a catalog on read-only storage fails before the
            // nonfatal migration handling below can preserve ordinary reads.
            match Connection::open_with_flags(path, db_read_only_flags()) {
                Ok(conn) => {
                    tracing::warn!(
                        "Opened scheduler catalog {path} read-only after read-write open failed: \
                         {read_write_error}"
                    );
                    conn
                }
                Err(_) => return Err(read_write_error),
            }
        }
    };
    configure_scheduler_busy_timeout(&conn)?;
    configure_scheduler_page_cache(&conn)?;
    upgrade_psf_guard_tables(&conn, path);
    Ok(conn)
}

/// Bring PSF Guard's own tables in this catalog up to the shape this build
/// reads, once, as the catalog is opened.
///
/// It used to happen on whichever write path ran first — an import, a sync, a
/// master build — so a catalog that was only ever read kept an old shape, and
/// the first query naming a newer column failed with a raw
/// `no such column` from inside a stack. Opening is the one moment every
/// caller passes through, so it is where the upgrade belongs.
///
/// A failure here is never fatal. The catalog may sit on read-only storage or
/// belong to another user; it still serves every read that does not need the
/// newer columns. Calibration remains available when the physical columns are
/// already present; otherwise its readers report no library rather than
/// failing. The warning says which catalog to look at.
fn upgrade_psf_guard_tables(conn: &Connection, path: &str) {
    match psf_stacking::calibration::migrate_existing(conn) {
        Ok(true) => tracing::info!("Upgraded PSF Guard tables in {path}"),
        Ok(false) => {}
        Err(error) => {
            let effect = if psf_stacking::calibration::schema_supports_current_reads(conn) {
                "The existing calibration tables remain readable."
            } else {
                "Calibration will be reported as unavailable for this catalog."
            };
            tracing::warn!("Could not upgrade PSF Guard tables in {path}: {error:#}. {effect}");
        }
    }
}

/// Whether an operation exhausted SQLite's configured lock wait.
///
/// Database helpers add context before returning errors, so inspect the full
/// chain rather than only the outermost cause. This classification belongs at
/// the HTTP boundary: busy/locked is an operational database failure, not bad
/// client input.
pub fn error_is_sqlite_contention(err: &anyhow::Error) -> bool {
    use rusqlite::ffi::ErrorCode;

    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(sqlite, _))
                if matches!(sqlite.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
        )
    })
}

/// Whether an anyhow chain contains a SQLite engine failure. Callers use
/// this to keep filesystem, I/O, corruption, and lock failures from being
/// reported as malformed HTTP input while still classifying their own
/// preflight validation errors separately.
pub fn error_has_sqlite_failure(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|cause| cause.downcast_ref::<rusqlite::Error>().is_some())
}

/// SQLite failures caused by the running host rather than invalid row data.
/// Constraint/type/schema failures are deliberately excluded because remote
/// bundle materialization uses those to reject malformed client input.
pub fn error_is_sqlite_operational_failure(err: &anyhow::Error) -> bool {
    use rusqlite::ffi::ErrorCode;

    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(sqlite, _))
                if matches!(
                    sqlite.code,
                    ErrorCode::DatabaseBusy
                        | ErrorCode::DatabaseLocked
                        | ErrorCode::PermissionDenied
                        | ErrorCode::OutOfMemory
                        | ErrorCode::ReadOnly
                        | ErrorCode::OperationInterrupted
                        | ErrorCode::SystemIoFailure
                        | ErrorCode::DatabaseCorrupt
                        | ErrorCode::DiskFull
                        | ErrorCode::CannotOpen
                        | ErrorCode::FileLockingProtocolFailed
                        | ErrorCode::NotADatabase
                )
        )
    })
}

#[cfg(test)]
mod error_tests {
    use super::*;

    #[test]
    fn sqlite_contention_is_classified_through_context() {
        use rusqlite::ffi::{Error as FfiError, SQLITE_BUSY, SQLITE_LOCKED};

        for code in [SQLITE_BUSY, SQLITE_LOCKED] {
            let contention = rusqlite::Error::SqliteFailure(FfiError::new(code), None);
            let wrapped = anyhow::Error::new(contention)
                .context("querying scheduler rows")
                .context("creating remote export");
            assert!(error_is_sqlite_contention(&wrapped));
        }
        assert!(!error_is_sqlite_contention(&anyhow::anyhow!(
            "validation failed"
        )));
    }
}
