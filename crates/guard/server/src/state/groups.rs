//! The parts of [`super::AppState`] whose fields change together, each with
//! the methods that read and change them.

use std::path::PathBuf;
use std::sync::{Mutex, RwLock};

/// The database registry file and the files that sit beside it, with the
/// locks that keep their read-modify-write cycles one at a time.
pub struct RegistryFiles {
    /// Path to the on-disk database registry that mirrors
    /// `AppState::databases`. When set, the CRUD endpoints
    /// (`POST/PUT/DELETE /api/databases/...`) persist changes here. `None`
    /// disables the CRUD endpoints (e.g. in tests).
    pub path: RwLock<Option<PathBuf>>,
    /// Serializes registry load-modify-save cycles. Every writer must hold
    /// it: the management CRUD routes and the pairing/revoke exchange all
    /// read the file, mutate, and save — two interleaved writers silently
    /// drop one write.
    pub write: psf_guard_core::db_registry::RegistryLock,
    /// Serializes read-modify-write cycles on the processing-setups file that
    /// sits beside the registry. The file is tiny; a mutex beats a cache.
    pub processing_setups_write: Mutex<()>,
    /// Serializes read-modify-write cycles on the user preferences file
    /// beside the registry, as for processing setups.
    pub user_preferences_write: Mutex<()>,
}

impl Default for RegistryFiles {
    fn default() -> Self {
        Self {
            path: RwLock::new(None),
            write: Default::default(),
            processing_setups_write: Mutex::new(()),
            user_preferences_write: Mutex::new(()),
        }
    }
}

impl RegistryFiles {
    /// Attach the path of the on-disk registry that mirrors this state.
    /// Required (but not sufficient) for the CRUD endpoints to function — see
    /// also [`Access::set_database_management`].
    pub fn set_path(&self, path: Option<PathBuf>) {
        *self.path.write().unwrap() = path;
    }
}

/// Downloads and installs a person starts in Settings, each one at a time,
/// with progress that survives closing and reopening the page.
#[derive(Default)]
pub struct Installs {
    /// Seiza catalog installation.
    pub catalogs: crate::installs::catalog_install::CatalogInstallManager,
    /// The download of ONNX Runtime, the noise model or the sharpen model.
    pub models: crate::installs::noise_model::NoiseModelDownloads,
    /// The offline sky map install.
    pub sky_maps: crate::installs::sky_map_admin::SkyMapInstalls,
}

/// Transfers between databases, previewed before they apply.
pub struct Transfers {
    /// Durable, preview-first database transfer state.
    pub previews: psf_guard_sync::previews::SyncPreviewManager,
    /// Serializes guarded transfer applies so one preview cannot invalidate
    /// another between its stale check and transaction.
    pub apply_lock: tokio::sync::Mutex<()>,
}

impl Transfers {
    /// Transfer state stored below `cache_dir`.
    pub fn new(cache_dir: impl AsRef<std::path::Path>) -> Self {
        Self {
            previews: psf_guard_sync::previews::SyncPreviewManager::new(cache_dir),
            apply_lock: tokio::sync::Mutex::new(()),
        }
    }
}

/// Other computers that sync with this server: remote sync clients and the
/// N.I.N.A. Sync plugin.
pub struct RemoteClients {
    /// Outstanding one-time pairing codes (see `server::pairing`).
    pub pairing: psf_guard_sync::pairing::PairingStore,
    /// Export bundles built for remote sync clients, capacity- and time-bound.
    pub exports: psf_guard_sync::remote_sync::ExportStore,
    /// Long-running remote preview builds requested with `Prefer: respond-async`.
    pub preview_jobs: psf_guard_sync::remote_sync::PreviewJobStore,
    /// Append-only record of remote sync actions, so an operator can tell
    /// afterwards which token-holder changed the scheduler database and when.
    pub audit: psf_guard_sync::remote_audit::RemoteAuditLog,
    /// What N.I.N.A.'s sequence is doing, per database, as Sync reports it.
    pub sync_sequences: psf_guard_sync::sync_sequence::SyncSequenceStatuses,
    /// When each paired Sync client last called, and what it reported.
    pub sync_contacts: psf_guard_sync::sync_plugin::SyncContacts,
}

impl RemoteClients {
    /// The clients' records stored below `cache_dir`.
    pub fn new(cache_dir: impl AsRef<std::path::Path>) -> Self {
        let cache_dir = cache_dir.as_ref();
        Self {
            pairing: psf_guard_sync::pairing::PairingStore::new(),
            exports: psf_guard_sync::remote_sync::ExportStore::new(),
            preview_jobs: psf_guard_sync::remote_sync::PreviewJobStore::new(),
            audit: psf_guard_sync::remote_audit::RemoteAuditLog::new(cache_dir),
            sync_sequences: Default::default(),
            sync_contacts: psf_guard_sync::sync_plugin::SyncContacts::new(cache_dir),
        }
    }

    /// As [`Self::new`], with the Sync contacts kept in memory, for tests.
    #[doc(hidden)]
    pub fn new_for_test(cache_dir: impl AsRef<std::path::Path>) -> Self {
        Self {
            pairing: psf_guard_sync::pairing::PairingStore::new(),
            exports: psf_guard_sync::remote_sync::ExportStore::new(),
            preview_jobs: psf_guard_sync::remote_sync::PreviewJobStore::new(),
            audit: psf_guard_sync::remote_audit::RemoteAuditLog::new(cache_dir.as_ref()),
            sync_sequences: Default::default(),
            sync_contacts: psf_guard_sync::sync_plugin::SyncContacts::in_memory(),
        }
    }
}

/// The managers of the server's jobs. Each keeps the jobs of one kind: what
/// runs now, what waits, and what the last run left.
#[derive(Default)]
pub struct Jobs {
    /// Process-global, single-flight project stacking preview jobs. Full-frame
    /// stacking is memory intensive, so groups and databases share one permit.
    pub stack_previews: psf_guard_stack_preview::StackPreviewManager<crate::state::AppState>,
    /// Refreshes of remembered stack previews waiting on new frames or grades.
    pub auto_stacks: psf_guard_stack_preview::automatic::AutomaticStackRefresh,
    /// Workers that run tasks for this server, this server's own included,
    /// and the tasks waiting for one.
    pub workers: crate::workers::Workers,
    /// Backups from Settings and on a schedule: the run under way and the
    /// last one.
    pub backups: crate::backup_job::BackupManager,
    /// Target Scheduler imports and the automatic copies of a catalog's
    /// file.
    pub ts_sync: psf_guard_sync::ts_sync_run::Manager,
    /// Runs waiting for their turn, across every database.
    pub wbpp_queue: psf_guard_stack_preview::wbpp_queue::WbppQueue<crate::state::AppState>,
    /// The cleanup of old run folders when a volume fills.
    pub wbpp_storage: psf_guard_stack_preview::wbpp_storage::Manager,
    /// The catalog jobs of this server, one per catalog of each kind.
    pub catalogs: crate::databases::catalog_jobs::CatalogJobRegistry,
    /// Previews a person waits for, where the newest request wins.
    pub previews: crate::previews::Previews,
    /// What the storage passes keep between passes.
    pub cache_budget: psf_guard_stack_preview::cache_budget::CacheBudget,
    /// What the jobs route keeps between polls.
    pub route_cache: crate::jobs::JobsCache,
}
