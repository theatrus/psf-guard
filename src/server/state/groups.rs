//! The parts of [`super::AppState`] whose fields change together, each with
//! the methods that read and change them.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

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
    pub write: tokio::sync::Mutex<()>,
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
            write: tokio::sync::Mutex::new(()),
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

/// Who may use the server, and what the server shows every visitor.
pub struct Access {
    /// Optional browser/server authentication. Tauri leaves this unset.
    server_auth: RwLock<Option<crate::server::auth::ServerAuth>>,
    /// Whether a caller without a session is trusted while no user accounts
    /// exist. True for a loopback bind — the desktop app and local
    /// development. False once the server listens on a routable address, so
    /// an open port cannot read or change a catalog without a login.
    anonymous_trusted: RwLock<bool>,
    /// Whether HTTP clients are allowed to call the database CRUD endpoints.
    /// Required *in addition to* the registry path being set, so an
    /// untrustworthy client cannot mutate the user's configuration even if
    /// the server has a registry to persist to.
    database_management: RwLock<bool>,
    /// Optional plain-text notice displayed below the application header.
    site_banner: RwLock<Option<crate::config::SiteBannerConfig>>,
}

impl Default for Access {
    fn default() -> Self {
        Self {
            server_auth: RwLock::new(None),
            anonymous_trusted: RwLock::new(true),
            database_management: RwLock::new(false),
            site_banner: RwLock::new(None),
        }
    }
}

impl Access {
    pub fn set_server_auth(&self, auth: Option<crate::server::auth::ServerAuth>) {
        *self.server_auth.write().unwrap() = auth;
    }

    pub fn server_auth(&self) -> Option<crate::server::auth::ServerAuth> {
        self.server_auth.read().unwrap().clone()
    }

    /// Say whether a session-less caller is trusted while the server has no
    /// user accounts. Loopback servers set this true; a routable bind sets it
    /// false so the API answers 401 until an operator adds a user.
    pub fn set_anonymous_trusted(&self, trusted: bool) {
        *self.anonymous_trusted.write().unwrap() = trusted;
    }

    pub fn anonymous_trusted(&self) -> bool {
        *self.anonymous_trusted.read().unwrap()
    }

    /// Toggle the database CRUD endpoints. When false, mutating routes on
    /// `/api/databases` return 403.
    pub fn set_database_management(&self, allow: bool) {
        *self.database_management.write().unwrap() = allow;
    }

    pub fn database_management_allowed(&self) -> bool {
        *self.database_management.read().unwrap()
    }

    pub fn set_site_banner(&self, banner: Option<crate::config::SiteBannerConfig>) {
        *self.site_banner.write().unwrap() = banner;
    }

    pub fn site_banner(&self) -> Option<crate::config::SiteBannerConfig> {
        self.site_banner.read().unwrap().clone()
    }
}

/// Downloads and installs a person starts in Settings, each one at a time,
/// with progress that survives closing and reopening the page.
#[derive(Default)]
pub struct Installs {
    /// Seiza catalog installation.
    pub catalogs: crate::server::catalog_install::CatalogInstallManager,
    /// The download of ONNX Runtime, the noise model or the sharpen model.
    pub models: crate::server::noise_model::NoiseModelDownloads,
    /// The offline sky map install.
    pub sky_maps: crate::server::sky_map_admin::SkyMapInstalls,
}

/// What the server keeps for PSF Studio.
pub struct StudioState {
    /// PSF Studio connects waiting for approval, and link tickets (see
    /// `server::studio_connect`).
    pub connects: crate::server::studio_connect::StudioConnects,
    /// Saves of Studio documents, one at a time (see
    /// `server::studio_documents`).
    pub documents_write: Mutex<()>,
    /// Moves of a database's Studio files to another folder, while they
    /// run (see `server::studio_home`).
    pub home_moves: crate::server::studio_home::StudioHomeMoves,
}

impl Default for StudioState {
    fn default() -> Self {
        Self {
            connects: crate::server::studio_connect::StudioConnects::new(),
            documents_write: Mutex::new(()),
            home_moves: Default::default(),
        }
    }
}

/// Transfers between databases, previewed before they apply.
pub struct Transfers {
    /// Durable, preview-first database transfer state.
    pub previews: crate::server::sync_preview::SyncPreviewManager,
    /// Serializes guarded transfer applies so one preview cannot invalidate
    /// another between its stale check and transaction.
    pub apply_lock: tokio::sync::Mutex<()>,
}

impl Transfers {
    /// Transfer state stored below `cache_dir`.
    pub fn new(cache_dir: impl AsRef<std::path::Path>) -> Self {
        Self {
            previews: crate::server::sync_preview::SyncPreviewManager::new(cache_dir),
            apply_lock: tokio::sync::Mutex::new(()),
        }
    }
}

/// Other computers that sync with this server: remote sync clients and the
/// N.I.N.A. Sync plugin.
pub struct RemoteClients {
    /// Outstanding one-time pairing codes (see `server::pairing`).
    pub pairing: crate::server::pairing::PairingStore,
    /// Export bundles built for remote sync clients, capacity- and time-bound.
    pub exports: crate::server::remote_sync::ExportStore,
    /// Long-running remote preview builds requested with `Prefer: respond-async`.
    pub preview_jobs: crate::server::remote_sync::PreviewJobStore,
    /// Append-only record of remote sync actions, so an operator can tell
    /// afterwards which token-holder changed the scheduler database and when.
    pub audit: crate::server::remote_audit::RemoteAuditLog,
    /// What N.I.N.A.'s sequence is doing, per database, as Sync reports it.
    pub sync_sequences: crate::server::sync_sequence::SyncSequenceStatuses,
    /// When each paired Sync client last called, and what it reported.
    pub sync_contacts: crate::server::rig_plugins::SyncContacts,
}

impl RemoteClients {
    /// The clients' records stored below `cache_dir`.
    pub fn new(cache_dir: impl AsRef<std::path::Path>) -> Self {
        let cache_dir = cache_dir.as_ref();
        Self {
            pairing: crate::server::pairing::PairingStore::new(),
            exports: crate::server::remote_sync::ExportStore::new(),
            preview_jobs: crate::server::remote_sync::PreviewJobStore::new(),
            audit: crate::server::remote_audit::RemoteAuditLog::new(cache_dir),
            sync_sequences: Default::default(),
            sync_contacts: crate::server::rig_plugins::SyncContacts::new(cache_dir),
        }
    }

    /// As [`Self::new`], with the Sync contacts kept in memory, for tests.
    #[doc(hidden)]
    pub fn new_for_test(cache_dir: impl AsRef<std::path::Path>) -> Self {
        Self {
            pairing: crate::server::pairing::PairingStore::new(),
            exports: crate::server::remote_sync::ExportStore::new(),
            preview_jobs: crate::server::remote_sync::PreviewJobStore::new(),
            audit: crate::server::remote_audit::RemoteAuditLog::new(cache_dir.as_ref()),
            sync_sequences: Default::default(),
            sync_contacts: crate::server::rig_plugins::SyncContacts::in_memory(),
        }
    }
}

/// What every CPU-heavy job shares: the worker policy, the worker budgets it
/// leases from, and the interactive jobs that background work yields to.
/// `AppState`'s methods (`lease_workers`, `begin_named_interactive_job`,
/// `wait_for_interactive_work` and the rest) read and change it.
#[derive(Default)]
pub(crate) struct Work {
    /// Tuning policy for the parallel scans and background pre-generation (see
    /// `concurrency::WorkerPolicy`). Process-global; sourced from the TOML
    /// `[server]` ratios, otherwise the compiled-in defaults.
    pub(super) policy: RwLock<crate::concurrency::WorkerPolicy>,
    /// The policy the server config file gave, before any shares chosen in
    /// Settings; what "use the default" goes back to.
    pub(super) configured_policy: RwLock<crate::concurrency::WorkerPolicy>,
    /// Interactive (user-triggered) CPU-heavy jobs currently running,
    /// process-wide, each with a name a person reads. Background work reads
    /// this to yield: while any runs, pre-generation pauses so it doesn't
    /// compete for cores or memory with a scan the user is waiting on, and
    /// work that waits can say what it waits for. An `Arc` so an
    /// [`super::InteractiveJobGuard`] can remove its job on drop from a
    /// `spawn_blocking` task.
    pub(super) interactive_jobs: Arc<super::InteractiveJobs>,
    /// The interactive and background worker budgets every CPU-heavy job
    /// leases its workers from (see [`crate::concurrency::WorkerBudgets`]).
    pub(super) budgets: Arc<crate::concurrency::WorkerBudgets>,
}
