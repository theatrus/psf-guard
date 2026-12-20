//! One catalog: the database file a set of frames, plans and grades is in,
//! the folders PSF Guard keeps for it, and the connection to it.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use psf_stacking::ids::DatabaseId;
use rusqlite::Connection;

/// A catalog as every part of PSF Guard reads it: its slug, name and file,
/// its folders, and one connection shared by every clone.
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
    pub connection: CatalogConnection,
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
    /// file has been replaced on disk since it was opened. Every query path
    /// goes through here, so an external swap heals on the next request
    /// rather than failing forever.
    pub fn db(&self) -> Arc<Mutex<Connection>> {
        self.connection.ensure_fresh(&self.id, &self.database_path);
        Arc::clone(&self.connection.conn)
    }

    /// Open the database file again whatever its identity, and clear what
    /// the reopen hooks clear.
    pub fn reopen(&self) {
        self.connection.reopen(&self.id, &self.database_path);
    }

    /// Run a query: lock the connection, hand `f` a ready `Database`, and
    /// reopen and retry once if the query fails with a corruption-class
    /// error. `db()` already catches the common external swap (an atomic
    /// `rename` changes the file's identity); this also recovers from an
    /// in-place overwrite that keeps the inode. `f` may run twice, so keep
    /// it idempotent: a read, or a single transactional write.
    pub fn with_db<T>(
        &self,
        f: impl Fn(&psf_stacking::db::Database) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        self.connection.ensure_fresh(&self.id, &self.database_path);
        let run = || -> anyhow::Result<T> {
            let conn = lock_recover(&self.connection.conn);
            let db = psf_stacking::db::Database::new(&conn);
            f(&db)
        };
        match run() {
            Ok(value) => Ok(value),
            Err(e) if error_is_corruption(&e) => {
                tracing::warn!(
                    "db={} query hit a corruption-class error ({}); reopening connection and retrying",
                    self.id,
                    e
                );
                self.connection.reopen(&self.id, &self.database_path);
                run()
            }
            Err(e) => Err(e),
        }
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

/// What runs when a catalog's connection is opened again, while the new
/// connection is locked. It must not take the connection.
type ReopenHook = Box<dyn Fn() + Send + Sync>;

/// One connection to a catalog's file, shared by every clone of the
/// catalog, which reopens itself when the file is replaced.
#[derive(Clone)]
pub struct CatalogConnection {
    conn: Arc<Mutex<Connection>>,
    fingerprint: Arc<Mutex<Option<FileFingerprint>>>,
    reopen_lock: Arc<Mutex<()>>,
    on_reopen: Arc<RwLock<Vec<ReopenHook>>>,
}

impl CatalogConnection {
    /// `conn`, opened on the file at `database_path`.
    pub fn new(conn: Connection, database_path: &str) -> Self {
        Self {
            conn: Arc::new(Mutex::new(conn)),
            fingerprint: Arc::new(Mutex::new(fingerprint_path(database_path))),
            reopen_lock: Arc::new(Mutex::new(())),
            on_reopen: Arc::default(),
        }
    }

    /// Run `hook` each time the connection opens the file again, such as
    /// clearing a cache of what the old file held. It runs while the new
    /// connection is locked and must not take it.
    pub fn on_reopen(&self, hook: impl Fn() + Send + Sync + 'static) {
        self.on_reopen.write().unwrap().push(Box::new(hook));
    }

    /// Swap in `new_conn` and run the reopen hooks while it is locked.
    fn install(&self, new_conn: Connection) {
        let mut conn = lock_recover(&self.conn);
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
