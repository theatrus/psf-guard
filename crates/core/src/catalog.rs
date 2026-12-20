//! One catalog: the database file a set of frames, plans and grades is in,
//! the folders PSF Guard keeps for it, and the connection to it.

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};

use psf_stacking::ids::DatabaseId;
use rusqlite::Connection;

/// A catalog as every part of PSF Guard reads it: its slug, name and file,
/// its folders, and the store every clone shares.
#[derive(Clone)]
pub struct Catalog {
    /// The slug the URLs use.
    pub id: DatabaseId,
    pub name: String,
    pub database_path: String,
    /// The image folders as Settings lists them.
    pub image_dirs: Vec<String>,
    pub image_dir_paths: Vec<PathBuf>,
    /// Cached previews and measurements, below the cache root.
    pub cache_dir_path: PathBuf,
    /// Stacks, below the stack root.
    pub stack_root: PathBuf,
    /// Calibration masters, below the calibration root.
    pub calibration_root: PathBuf,
    /// The folder Settings chose for the catalog's Studio files.
    pub studio_home: StudioHome,
    pub store: CatalogStore,
}

impl Catalog {
    /// The image folders that exist now, in their configured order, and the
    /// ones that do not. A missing folder is skipped by an import of the
    /// database's folders rather than failing it.
    pub fn split_image_dirs(&self) -> (Vec<String>, Vec<String>) {
        self.image_dirs
            .iter()
            .cloned()
            .partition(|dir| std::path::Path::new(dir).is_dir())
    }

    /// This catalog's per-image cache files.
    pub fn cache(&self) -> crate::cache::CacheManager {
        crate::cache::CacheManager::new(&self.cache_dir_path)
    }

    /// The catalog's key, from its database path.
    pub fn key(&self) -> CatalogKey {
        if self.database_path == ":memory:" {
            CatalogKey::in_memory(&self.id)
        } else {
            CatalogKey::of(&self.database_path)
        }
    }

    /// Hand out the shared connection, first reopening it if the database
    /// file has been replaced on disk since it was opened.
    ///
    /// Prefer [`Catalog::read`] and [`Catalog::write`], which run the work
    /// off the async threads, or their blocking forms on a job's thread.
    pub fn db(&self) -> Arc<Mutex<Connection>> {
        self.store.ensure_fresh(&self.id, &self.database_path);
        Arc::clone(&self.store.conn)
    }

    /// Open the database file again whatever its identity, and clear what
    /// the reopen hooks clear.
    pub fn reopen(&self) {
        self.store.reopen(&self.id, &self.database_path);
    }

    /// Run `f` on a blocking thread, as [`Catalog::read_blocking`] does.
    pub async fn read<T, E>(
        &self,
        f: impl Fn(&Connection) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E>
    where
        T: Send + 'static,
        E: StoreError + Send + 'static,
    {
        let (store, id, path) = self.store_and_file();
        tokio::task::spawn_blocking(move || store.read_blocking(&id, &path, f))
            .await
            .map_err(|_| E::from(StoreFailure))?
    }

    /// Run `f` on a blocking thread, as [`Catalog::write_blocking`] does.
    pub async fn write<T, E>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E>
    where
        T: Send + 'static,
        E: StoreError + Send + 'static,
    {
        let (store, id, path) = self.store_and_file();
        tokio::task::spawn_blocking(move || store.write_blocking(&id, &path, f))
            .await
            .map_err(|_| E::from(StoreFailure))?
    }

    /// Read on this thread, which may wait: a job's thread or a blocking
    /// thread, never an async one. A statement in `f` that changes the
    /// file fails with "attempt to write a readonly database".
    ///
    /// When `f` fails because the file looks replaced with other bytes, the
    /// store opens the file again and runs `f` once more, so `f` must be
    /// safe to run twice.
    pub fn read_blocking<T, E: StoreError>(
        &self,
        f: impl Fn(&Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        self.store.read_blocking(&self.id, &self.database_path, f)
    }

    /// Write on this thread, which may wait. A function that reads before it
    /// writes, or writes more than one statement, opens its own
    /// transaction with `TransactionBehavior::Immediate`.
    ///
    /// When `f` fails because the file looks replaced with other bytes, the
    /// store opens the file again for the next piece of work but does not
    /// run `f` again.
    pub fn write_blocking<T, E: StoreError>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        self.store.write_blocking(&self.id, &self.database_path, f)
    }

    /// The store, and the id and file it reaches, for work on another
    /// thread.
    fn store_and_file(&self) -> (CatalogStore, DatabaseId, String) {
        (
            self.store.clone(),
            self.id.clone(),
            self.database_path.clone(),
        )
    }
}

/// The folder Settings chose for a catalog's Studio files, shared by every
/// clone of the catalog. `None` is the default folder beside the registry.
#[derive(Clone, Debug, Default)]
pub struct StudioHome(Arc<RwLock<Option<PathBuf>>>);

impl StudioHome {
    pub fn chosen(&self) -> Option<PathBuf> {
        self.0.read().unwrap().clone()
    }

    pub fn set(&self, folder: Option<PathBuf>) {
        *self.0.write().unwrap() = folder;
    }
}

/// Why the store could not run a piece of work: the blocking thread that
/// ran it panicked or the runtime shut down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreFailure;

impl fmt::Display for StoreFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the catalog's database work ended before it finished")
    }
}

impl std::error::Error for StoreFailure {}

impl From<StoreFailure> for psf_guard_api::error::AppError {
    fn from(failure: StoreFailure) -> Self {
        Self::InternalError(failure.to_string())
    }
}

/// An error the store's functions return: it can carry a
/// [`StoreFailure`], and it tells whether the file looks replaced with
/// other bytes, after which the store opens the file again.
pub trait StoreError: From<StoreFailure> {
    fn is_corruption(&self) -> bool;
}

impl StoreError for anyhow::Error {
    fn is_corruption(&self) -> bool {
        error_is_corruption(self)
    }
}

impl StoreError for psf_guard_api::error::AppError {
    /// `AppError::db` keeps only the message, so this matches SQLite's own
    /// text for `SQLITE_CORRUPT` and `SQLITE_NOTADB`.
    fn is_corruption(&self) -> bool {
        matches!(
            self,
            Self::DatabaseError(message)
                if message.contains("database disk image is malformed")
                    || message.contains("file is not a database")
        )
    }
}

/// The read-only connections a store's reads share, opened when first
/// needed, at most `limit` of them. A read that finds none free waits for
/// one rather than opening another.
struct Readers {
    limit: usize,
    state: Mutex<ReaderState>,
    returned: Condvar,
}

#[derive(Default)]
struct ReaderState {
    idle: Vec<Connection>,
    /// Connections open now, idle or in use.
    open: usize,
    /// Counts reopens of the file, so a connection to the old file closes
    /// when it comes back.
    generation: u64,
}

impl Readers {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            state: Mutex::default(),
            returned: Condvar::new(),
        }
    }

    /// A free reader, waiting for one when all `limit` are in use, or
    /// `None` when the store has no readers or one cannot be opened.
    fn take(&self, database_path: &str) -> Option<Reader<'_>> {
        if self.limit == 0 {
            return None;
        }
        let mut state = lock_recover(&self.state);
        loop {
            if let Some(conn) = state.idle.pop() {
                return Some(Reader {
                    readers: self,
                    conn: Some(conn),
                    generation: state.generation,
                });
            }
            if state.open < self.limit {
                state.open += 1;
                let generation = state.generation;
                drop(state);
                return match open_reader(database_path) {
                    Ok(conn) => Some(Reader {
                        readers: self,
                        conn: Some(conn),
                        generation,
                    }),
                    Err(error) => {
                        tracing::warn!(
                            "could not open a reader on {database_path}: {error}; reading on the writer"
                        );
                        lock_recover(&self.state).open -= 1;
                        self.returned.notify_one();
                        None
                    }
                };
            }
            state = self
                .returned
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Close the idle readers on the old file; the ones in use close when
    /// they come back.
    fn forget(&self) {
        let mut state = lock_recover(&self.state);
        state.open -= state.idle.len();
        state.idle.clear();
        state.generation += 1;
        drop(state);
        self.returned.notify_all();
    }
}

fn open_reader(database_path: &str) -> rusqlite::Result<Connection> {
    crate::scheduler_connection::open_scheduler_connection_with_flags(
        database_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_URI
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

/// A reader in use. It goes back to the store when dropped, also when the
/// read panics.
struct Reader<'a> {
    readers: &'a Readers,
    conn: Option<Connection>,
    generation: u64,
}

impl Reader<'_> {
    fn connection(&self) -> &Connection {
        self.conn
            .as_ref()
            .expect("a reader holds its connection until dropped")
    }
}

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        let mut state = lock_recover(&self.readers.state);
        if state.generation == self.generation {
            state.idle.push(conn);
        } else {
            state.open -= 1;
        }
        drop(state);
        self.readers.returned.notify_one();
    }
}

/// SQLite's `query_only` setting, on while a read runs on the writer
/// connection, so a write in a read fails as it will on a read-only
/// connection. Dropping it turns the setting off again, also when the read
/// panics.
struct QueryOnly<'a>(&'a Connection);

impl<'a> QueryOnly<'a> {
    fn on(conn: &'a Connection) -> Self {
        if let Err(error) = conn.pragma_update(None, "query_only", true) {
            tracing::warn!("could not make a catalog read query-only: {error}");
        }
        Self(conn)
    }
}

impl Drop for QueryOnly<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.0.pragma_update(None, "query_only", false) {
            tracing::error!("could not end a catalog read's query-only setting: {error}");
        }
    }
}

/// What runs when a catalog's connection is opened again, while the new
/// connection is locked. It must not take the connection.
type ReopenHook = Box<dyn Fn() + Send + Sync>;

/// The connection to one catalog's file, shared by every clone of the
/// catalog: the one writer connection, and what opens the file again when
/// it is replaced. The file is the catalog's `database_path`.
///
/// Work reaches the file through [`Catalog::read`] and [`Catalog::write`],
/// which run it on a blocking thread, or their blocking forms on a thread
/// that may wait. No lock is held on an async thread.
#[derive(Clone)]
pub struct CatalogStore {
    conn: Arc<Mutex<Connection>>,
    /// Read-only connections that reads share; none for a store without
    /// readers.
    readers: Arc<Readers>,
    /// Whether the file keeps the rollback journal. There a read holds the
    /// gate shared and a write holds it alone, so a write waits for the
    /// reads in PSF Guard instead of for SQLite's busy timeout. A read that
    /// arrives while a write waits goes after the write, so a steady run of
    /// reads cannot hold a write off.
    rollback_journal: Arc<AtomicBool>,
    gate: Arc<parking_lot::RwLock<()>>,
    fingerprint: Arc<Mutex<Option<FileFingerprint>>>,
    reopen_lock: Arc<Mutex<()>>,
    on_reopen: Arc<RwLock<Vec<ReopenHook>>>,
}

impl CatalogStore {
    /// The store of `conn`, opened on the file at `database_path`, which
    /// runs reads on `conn` too.
    pub fn new(conn: Connection, database_path: &str) -> Self {
        Self::with_readers(conn, database_path, 0)
    }

    /// The store of `conn`, opened on the file at `database_path`, which
    /// runs reads on up to `readers` read-only connections of their own,
    /// opened when first needed.
    pub fn with_readers(conn: Connection, database_path: &str, readers: usize) -> Self {
        let rollback_journal =
            crate::catalog_journal::current(&conn) == crate::catalog_journal::Journal::Rollback;
        Self {
            readers: Arc::new(Readers::new(readers)),
            rollback_journal: Arc::new(AtomicBool::new(rollback_journal)),
            gate: Arc::default(),
            conn: Arc::new(Mutex::new(conn)),
            fingerprint: Arc::new(Mutex::new(fingerprint_path(database_path))),
            reopen_lock: Arc::new(Mutex::new(())),
            on_reopen: Arc::default(),
        }
    }

    /// Run `hook` each time the store opens the file again, such as
    /// clearing a cache of what the old file held. It runs while the new
    /// connection is locked and must not take it.
    pub fn on_reopen(&self, hook: impl Fn() + Send + Sync + 'static) {
        self.on_reopen.write().unwrap().push(Box::new(hook));
    }

    fn read_blocking<T, E: StoreError>(
        &self,
        id: &DatabaseId,
        database_path: &str,
        f: impl Fn(&Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        self.ensure_fresh(id, database_path);
        let run = || {
            if let Some(reader) = self.readers.take(database_path) {
                let _gate = self
                    .rollback_journal
                    .load(Ordering::Acquire)
                    .then(|| self.gate.read());
                return f(reader.connection());
            }
            let conn = lock_recover(&self.conn);
            let _query_only = QueryOnly::on(&conn);
            f(&conn)
        };
        match run() {
            Err(error) if error.is_corruption() => {
                tracing::warn!(
                    "db={id} read hit a corruption-class error; opening the file again and retrying"
                );
                self.reopen(id, database_path);
                run()
            }
            result => result,
        }
    }

    fn write_blocking<T, E: StoreError>(
        &self,
        id: &DatabaseId,
        database_path: &str,
        f: impl FnOnce(&mut Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        self.ensure_fresh(id, database_path);
        let result = {
            let _gate = self
                .rollback_journal
                .load(Ordering::Acquire)
                .then(|| self.gate.write());
            let mut conn = lock_recover(&self.conn);
            f(&mut conn)
        };
        if let Err(error) = &result
            && error.is_corruption()
        {
            tracing::warn!("db={id} write hit a corruption-class error; opening the file again");
            self.reopen(id, database_path);
        }
        result
    }

    /// Swap in `new_conn` and run the reopen hooks while it is locked. The
    /// readers on the old file close as they come back.
    fn install(&self, new_conn: Connection) {
        let mut conn = lock_recover(&self.conn);
        self.rollback_journal.store(
            crate::catalog_journal::current(&new_conn) == crate::catalog_journal::Journal::Rollback,
            Ordering::Release,
        );
        self.readers.forget();
        *conn = new_conn;
        for hook in self.on_reopen.read().unwrap().iter() {
            hook();
        }
    }

    /// Reopen the connection if the file's identity changed since it was
    /// opened. One `stat` on the common unchanged path; the open runs
    /// without holding the connection lock, so queries keep running on the
    /// old connection until the swap.
    fn ensure_fresh(&self, id: &DatabaseId, database_path: &str) {
        let current = fingerprint_path(database_path);
        // Identity unchanged (or unstattable / non-unix, both `None`).
        if *lock_recover(&self.fingerprint) == current {
            return;
        }
        // Serialize reopens with a lock no query takes, and `try_lock` it:
        // when another thread is already reopening, use the current
        // connection this time (on unix the old inode stays readable) and
        // pick up the new one on a later call.
        let Ok(_reopen) = self.reopen_lock.try_lock() else {
            return;
        };
        if *lock_recover(&self.fingerprint) == current {
            return;
        }
        // The file could not be read (mid-replace): keep the old connection
        // and retry next time.
        let Some(new_fingerprint) = current else {
            return;
        };
        match crate::scheduler_connection::open_scheduler_connection(database_path) {
            Ok(new_conn) => {
                self.install(new_conn);
                *lock_recover(&self.fingerprint) = Some(new_fingerprint);
                tracing::info!(
                    "Database file for db={id} was replaced on disk ({database_path}); reopened connection"
                );
            }
            Err(e) => {
                // The fingerprint stays, so the next call retries.
                tracing::error!(
                    "Failed to reopen replaced database for db={id} ({database_path}): {e}. Keeping existing connection; will retry."
                );
            }
        }
    }

    /// Reopen the connection whatever the file's identity (after a
    /// corruption-class error). Holds the reopen lock across the open,
    /// which no query takes.
    fn reopen(&self, id: &DatabaseId, database_path: &str) {
        let _reopen = lock_recover(&self.reopen_lock);
        match crate::scheduler_connection::open_scheduler_connection(database_path) {
            Ok(new_conn) => {
                self.install(new_conn);
                *lock_recover(&self.fingerprint) = fingerprint_path(database_path);
                tracing::info!("Reopened connection for db={id} after a corruption-class error");
            }
            Err(e) => {
                tracing::error!("Forced reopen of db={id} ({database_path}) failed: {e}");
            }
        }
    }
}

/// A database file's identity, to detect it being replaced (written to a
/// temporary file and renamed over the old one) so a long-lived connection
/// to the old inode does not keep serving stale data. Writes through the
/// open connection keep the inode, so they do not change it; a content
/// signal such as the modification time would reopen after every grade.
///
/// Builds that are not Unix have no cheap stable inode, so the fingerprint
/// is `None` there and only a corruption-class error reopens the
/// connection (see [`Catalog::with_db`]).
#[derive(Clone, PartialEq, Eq, Debug)]
struct FileFingerprint {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

/// The identity of the file at `path`, or `None` when it cannot be read
/// (mid-replace) or the platform has no stable inode. `None` never equals a
/// real fingerprint, and a failed `stat` does not reopen against a file
/// that cannot be read.
fn fingerprint_path(path: &str) -> Option<FileFingerprint> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(path).ok()?;
        Some(FileFingerprint {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Lock a `Mutex`, recovering the guard when an earlier holder panicked. A
/// panic mid-query poisons the mutex but leaves the `Connection` sound, so
/// one bad request does not stop the catalog.
pub fn lock_recover<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether a rusqlite error shows that the connection's file was replaced
/// with other bytes: only `SQLITE_CORRUPT` and `SQLITE_NOTADB`, which never
/// clear on their own. Contention, passing I/O errors and failed opens are
/// left out, so a blip does not reopen the connection.
pub fn is_corruption_error(err: &rusqlite::Error) -> bool {
    use rusqlite::ffi::ErrorCode;
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _)
            if matches!(e.code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// Whether an `anyhow` error chain holds a corruption-class rusqlite error.
pub fn error_is_corruption(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<rusqlite::Error>()
            .is_some_and(is_corruption_error)
    })
}

/// Which catalog a job, a pause or a cache belongs to: the normalized path
/// of its database file. Every context opened on one file has the same
/// key, and the key stays the same when a context is rebuilt or the
/// catalog is renamed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CatalogKey(String);

impl CatalogKey {
    /// The key of the catalog whose database file is at `database_path`.
    pub fn of(database_path: &str) -> Self {
        Self(
            psf_stacking::hosted::normalized(std::path::Path::new(database_path))
                .to_string_lossy()
                .into_owned(),
        )
    }

    /// The key of an in-memory test catalog with slug `slug`: one per slug,
    /// since in-memory catalogs have no file.
    #[doc(hidden)]
    pub fn in_memory(slug: &DatabaseId) -> Self {
        Self(format!(":memory:{slug}"))
    }

    /// The key a job registry stored, as [`Self::as_str`] gave it.
    pub fn from_registry(stored: &str) -> Self {
        Self(stored.to_owned())
    }

    /// The key as a string, as job registries store it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::ops::Deref for CatalogKey {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for CatalogKey {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// The key is the database file's path, so it opens the file.
impl AsRef<std::path::Path> for CatalogKey {
    fn as_ref(&self) -> &std::path::Path {
        std::path::Path::new(&self.0)
    }
}

impl AsRef<std::ffi::OsStr> for CatalogKey {
    fn as_ref(&self) -> &std::ffi::OsStr {
        std::ffi::OsStr::new(&self.0)
    }
}

impl fmt::Display for CatalogKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_guard_api::error::AppError;

    fn store_on(dir: &std::path::Path) -> Catalog {
        catalog_on(dir, "DELETE", 0)
    }

    /// A catalog in `dir` with one table, keeping `journal`, whose reads
    /// share `readers` read-only connections.
    fn catalog_on(dir: &std::path::Path, journal: &str, readers: usize) -> Catalog {
        let path = dir.join("catalog.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", journal).unwrap();
        conn.execute_batch("CREATE TABLE note (id INTEGER PRIMARY KEY, text TEXT);")
            .unwrap();
        crate::scheduler_connection::configure_scheduler_busy_timeout(&conn).unwrap();
        let path = path.to_str().unwrap().to_owned();
        Catalog {
            id: "test".into(),
            name: "Test".into(),
            store: CatalogStore::with_readers(conn, &path, readers),
            database_path: path,
            image_dirs: Vec::new(),
            image_dir_paths: Vec::new(),
            cache_dir_path: dir.to_path_buf(),
            stack_root: dir.to_path_buf(),
            calibration_root: dir.to_path_buf(),
            studio_home: StudioHome::default(),
        }
    }

    #[tokio::test]
    async fn a_write_and_a_read_run_off_the_async_thread() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_on(dir.path());
        let async_thread = std::thread::current().id();
        store
            .write(move |conn| {
                assert_ne!(std::thread::current().id(), async_thread);
                conn.execute("INSERT INTO note (text) VALUES ('kept')", [])
                    .map_err(AppError::db)
            })
            .await
            .unwrap();
        let text: String = store
            .read(move |conn| {
                assert_ne!(std::thread::current().id(), async_thread);
                conn.query_row("SELECT text FROM note", [], |row| row.get(0))
                    .map_err(AppError::db)
            })
            .await
            .unwrap();
        assert_eq!(text, "kept");
    }

    #[tokio::test]
    async fn work_that_panics_returns_a_store_failure() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_on(dir.path());
        let result: Result<(), AppError> = store.read(|_| panic!("stopped")).await;
        assert!(matches!(result, Err(AppError::InternalError(_))));
        // The panic poisoned no lock the next piece of work needs.
        let count: i64 = store
            .read(|conn| {
                conn.query_row("SELECT COUNT(*) FROM note", [], |row| row.get(0))
                    .map_err(AppError::db)
            })
            .await
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn a_read_that_finds_the_file_corrupt_opens_it_again_and_retries() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_on(dir.path());
        let reopened = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&reopened);
        store.store.on_reopen(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let attempts = std::sync::atomic::AtomicUsize::new(0);
        let answer = store
            .read_blocking(|_| {
                if attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    Err(AppError::db("database disk image is malformed"))
                } else {
                    Ok(7)
                }
            })
            .unwrap();
        assert_eq!(answer, 7);
        assert_eq!(reopened.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn a_write_that_finds_the_file_corrupt_opens_it_again_without_retrying() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_on(dir.path());
        let attempts = std::sync::atomic::AtomicUsize::new(0);
        let result: Result<(), AppError> = store.write_blocking(|_| {
            attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(AppError::db("file is not a database"))
        });
        assert!(result.is_err());
        assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn a_read_cannot_write_and_a_write_after_it_can() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_on(dir.path());
        let refused: Result<usize, AppError> = store.read_blocking(|conn| {
            conn.execute("INSERT INTO note (text) VALUES ('no')", [])
                .map_err(AppError::db)
        });
        assert!(
            matches!(refused, Err(AppError::DatabaseError(message)) if message.contains("readonly"))
        );
        store
            .write_blocking(|conn| {
                conn.execute("INSERT INTO note (text) VALUES ('yes')", [])
                    .map_err(AppError::db)
            })
            .unwrap();
    }

    fn count(catalog: &Catalog) -> i64 {
        catalog
            .read_blocking(|conn| {
                conn.query_row("SELECT COUNT(*) FROM note", [], |row| row.get(0))
                    .map_err(AppError::db)
            })
            .unwrap()
    }

    /// Run `f` while another thread holds a read open until `f` returns.
    fn with_a_read_open(catalog: &Catalog, f: impl FnOnce()) {
        let (opened, open) = std::sync::mpsc::channel();
        let (done, finish) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                catalog
                    .read_blocking(|_| {
                        opened.send(()).unwrap();
                        let _ = finish.recv_timeout(std::time::Duration::from_secs(10));
                        Ok::<_, AppError>(())
                    })
                    .unwrap();
            });
            open.recv().unwrap();
            f();
            let _ = done.send(());
        });
    }

    #[test]
    fn reads_run_together_on_their_own_connections() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog_on(dir.path(), "WAL", 2);
        // With one connection the second read would wait for the first,
        // which waits for the second to finish: the read would never end.
        with_a_read_open(&catalog, || assert_eq!(count(&catalog), 0));
    }

    #[test]
    fn a_read_runs_while_a_write_is_open_on_write_ahead_logging() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog_on(dir.path(), "WAL", 2);
        let (writing, written) = std::sync::mpsc::channel();
        let (read, finish) = std::sync::mpsc::channel::<i64>();
        let catalog = &catalog;
        std::thread::scope(|scope| {
            scope.spawn(move || {
                catalog
                    .write_blocking(|conn| {
                        let tx = conn.transaction().map_err(AppError::db)?;
                        tx.execute("INSERT INTO note (text) VALUES ('open')", [])
                            .map_err(AppError::db)?;
                        writing.send(()).unwrap();
                        // The read sees the file before this commit.
                        assert_eq!(
                            finish.recv_timeout(std::time::Duration::from_secs(10)),
                            Ok(0)
                        );
                        tx.commit().map_err(AppError::db)
                    })
                    .unwrap();
            });
            written.recv().unwrap();
            read.send(count(catalog)).unwrap();
        });
        assert_eq!(count(catalog), 1);
    }

    #[test]
    fn a_write_waits_for_the_reads_on_the_rollback_journal() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = &catalog_on(dir.path(), "DELETE", 2);
        let wrote = &AtomicBool::new(false);
        let (opened, open) = std::sync::mpsc::channel();
        let (done, finish) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                catalog
                    .read_blocking(|_| {
                        opened.send(()).unwrap();
                        let _ = finish.recv_timeout(std::time::Duration::from_secs(10));
                        Ok::<_, AppError>(())
                    })
                    .unwrap();
            });
            open.recv().unwrap();
            scope.spawn(move || {
                catalog
                    .write_blocking(|conn| {
                        conn.execute("INSERT INTO note (text) VALUES ('after')", [])
                            .map_err(AppError::db)
                    })
                    .unwrap();
                wrote.store(true, Ordering::SeqCst);
            });
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert!(!wrote.load(Ordering::SeqCst), "the write ran during a read");
            done.send(()).unwrap();
        });
        assert!(wrote.load(Ordering::SeqCst));
        assert_eq!(count(catalog), 1);
    }

    #[test]
    fn a_read_that_arrives_while_a_write_waits_goes_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = &catalog_on(dir.path(), "DELETE", 2);
        let wrote = &AtomicBool::new(false);
        let (opened, open) = std::sync::mpsc::channel();
        let (done, finish) = std::sync::mpsc::channel::<()>();
        let (seen, saw) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                catalog
                    .read_blocking(|_| {
                        opened.send(()).unwrap();
                        let _ = finish.recv_timeout(std::time::Duration::from_secs(10));
                        Ok::<_, AppError>(())
                    })
                    .unwrap();
            });
            open.recv().unwrap();
            scope.spawn(move || {
                catalog
                    .write_blocking(|conn| {
                        wrote.store(true, Ordering::SeqCst);
                        conn.execute("INSERT INTO note (text) VALUES ('first')", [])
                            .map_err(AppError::db)
                    })
                    .unwrap();
            });
            std::thread::sleep(std::time::Duration::from_millis(100));
            scope.spawn(move || {
                let rows = count(catalog);
                seen.send((wrote.load(Ordering::SeqCst), rows)).unwrap();
            });
            std::thread::sleep(std::time::Duration::from_millis(100));
            done.send(()).unwrap();
        });
        assert_eq!(
            saw.recv().unwrap(),
            (true, 1),
            "the later read ran ahead of the waiting write"
        );
    }

    /// On the rollback journal. A file renamed over a catalog that keeps
    /// write-ahead logging is read through the old file's log, which stays
    /// beside it, with readers or without.
    #[cfg(unix)]
    #[test]
    fn readers_follow_a_replaced_file() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog_on(dir.path(), "DELETE", 2);
        assert_eq!(count(&catalog), 0);
        let other = tempfile::tempdir().unwrap();
        let replacement = catalog_on(other.path(), "DELETE", 0);
        replacement
            .write_blocking(|conn| {
                conn.execute("INSERT INTO note (text) VALUES ('new')", [])
                    .map_err(AppError::db)
            })
            .unwrap();
        drop(replacement);
        std::fs::rename(
            other.path().join("catalog.sqlite"),
            dir.path().join("catalog.sqlite"),
        )
        .unwrap();
        assert_eq!(count(&catalog), 1);
    }

    #[test]
    fn a_cache_watching_the_file_sees_a_write_on_any_connection() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog_on(dir.path(), "WAL", 2);
        let cache = Mutex::new(
            crate::exposure_groups::ProjectExposureGroupsCache::watching(&catalog.database_path),
        );
        let boundary = |catalog: &Catalog| {
            catalog
                .read_blocking(|conn| crate::exposure_groups::cached_night_boundary(&cache, conn))
                .unwrap()
        };
        boundary(&catalog);
        let before = cache
            .lock()
            .unwrap()
            .night_boundary
            .map(|(revision, _)| revision);
        catalog
            .write_blocking(|conn| {
                conn.execute("INSERT INTO note (text) VALUES ('changed')", [])
                    .map_err(AppError::db)
            })
            .unwrap();
        boundary(&catalog);
        let after = cache
            .lock()
            .unwrap()
            .night_boundary
            .map(|(revision, _)| revision);
        assert!(before.is_some() && after.is_some());
        assert!(before != after, "the write left the revision unchanged");
    }

    #[test]
    fn other_database_errors_are_not_corruption() {
        assert!(!AppError::db("database is locked").is_corruption());
        assert!(!AppError::NotFound.is_corruption());
        assert!(AppError::db("database disk image is malformed").is_corruption());
    }

    #[test]
    fn spellings_of_one_file_have_one_key() {
        let plain = CatalogKey::of("/data/catalogs/main.sqlite");
        assert_eq!(CatalogKey::of("/data/catalogs/./main.sqlite"), plain);
        assert_eq!(CatalogKey::of("/data/other/../catalogs/main.sqlite"), plain);
        assert_ne!(CatalogKey::of("/data/catalogs/second.sqlite"), plain);
    }

    #[test]
    fn a_relative_path_is_made_absolute() {
        let key = CatalogKey::of("main.sqlite");
        assert!(std::path::Path::new(key.as_str()).is_absolute());
        assert!(key.ends_with("main.sqlite"));
    }

    #[test]
    fn in_memory_catalogs_are_apart() {
        assert_ne!(
            CatalogKey::in_memory(&DatabaseId::from("a")),
            CatalogKey::in_memory(&DatabaseId::from("b"))
        );
    }
}
