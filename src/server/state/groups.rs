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
    site_banner: RwLock<Option<psf_guard_core::config::SiteBannerConfig>>,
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

    pub fn set_site_banner(&self, banner: Option<psf_guard_core::config::SiteBannerConfig>) {
        *self.site_banner.write().unwrap() = banner;
    }

    pub fn site_banner(&self) -> Option<psf_guard_core::config::SiteBannerConfig> {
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
    pub audit: psf_guard_frames::remote_audit::RemoteAuditLog,
    /// What N.I.N.A.'s sequence is doing, per database, as Sync reports it.
    pub sync_sequences: psf_guard_frames::sync_sequence::SyncSequenceStatuses,
    /// When each paired Sync client last called, and what it reported.
    pub sync_contacts: psf_guard_frames::sync_plugin::SyncContacts,
}

impl RemoteClients {
    /// The clients' records stored below `cache_dir`.
    pub fn new(cache_dir: impl AsRef<std::path::Path>) -> Self {
        let cache_dir = cache_dir.as_ref();
        Self {
            pairing: crate::server::pairing::PairingStore::new(),
            exports: crate::server::remote_sync::ExportStore::new(),
            preview_jobs: crate::server::remote_sync::PreviewJobStore::new(),
            audit: psf_guard_frames::remote_audit::RemoteAuditLog::new(cache_dir),
            sync_sequences: Default::default(),
            sync_contacts: psf_guard_frames::sync_plugin::SyncContacts::new(cache_dir),
        }
    }

    /// As [`Self::new`], with the Sync contacts kept in memory, for tests.
    #[doc(hidden)]
    pub fn new_for_test(cache_dir: impl AsRef<std::path::Path>) -> Self {
        Self {
            pairing: crate::server::pairing::PairingStore::new(),
            exports: crate::server::remote_sync::ExportStore::new(),
            preview_jobs: crate::server::remote_sync::PreviewJobStore::new(),
            audit: psf_guard_frames::remote_audit::RemoteAuditLog::new(cache_dir.as_ref()),
            sync_sequences: Default::default(),
            sync_contacts: psf_guard_frames::sync_plugin::SyncContacts::in_memory(),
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
    pub(super) policy: RwLock<psf_stacking::concurrency::WorkerPolicy>,
    /// The policy the server config file gave, before any shares chosen in
    /// Settings; what "use the default" goes back to.
    pub(super) configured_policy: RwLock<psf_stacking::concurrency::WorkerPolicy>,
    /// Interactive (user-triggered) CPU-heavy jobs currently running,
    /// process-wide, each with a name a person reads. Background work reads
    /// this to yield: while any runs, pre-generation pauses so it doesn't
    /// compete for cores or memory with a scan the user is waiting on, and
    /// work that waits can say what it waits for. An `Arc` so an
    /// [`super::InteractiveJobGuard`] can remove its job on drop from a
    /// `spawn_blocking` task.
    pub(super) interactive_jobs: Arc<super::InteractiveJobs>,
    /// The interactive and background worker budgets every CPU-heavy job
    /// leases its workers from (see [`psf_stacking::concurrency::WorkerBudgets`]).
    pub(super) budgets: Arc<psf_stacking::concurrency::WorkerBudgets>,
}

/// How the server encodes and warms image previews, and the queue that
/// makes them when a page asks.
pub struct ImagePreviews {
    /// How generated previews are encoded. PNG unless the TOML `[server]`
    /// section asks for JPEG.
    encoding: RwLock<psf_guard_core::preview_format::PreviewEncoding>,
    /// Whether previews default to colour when a request does not say. Also
    /// decides which rendition background pre-generation warms, so the warmed
    /// cache and the default view stay the same artifact.
    color_default: RwLock<bool>,
    /// Which previews background pre-generation makes ahead of a visit.
    pub pregeneration: crate::cli::PregenerationConfig,
    /// Bounded, interactive-priority queue for on-demand preview and
    /// annotated PNG generation (see `preview_queue`). Process-global, so
    /// total concurrent generation is bounded however many databases are
    /// loaded.
    pub queue: crate::server::preview_queue::PreviewQueue,
}

impl ImagePreviews {
    pub fn new(pregeneration: crate::cli::PregenerationConfig) -> Self {
        Self {
            encoding: RwLock::new(psf_guard_core::preview_format::PreviewEncoding::default()),
            color_default: RwLock::new(true),
            pregeneration,
            queue: crate::server::preview_queue::PreviewQueue::default(),
        }
    }

    /// Set how generated previews are encoded (from the TOML `[server]`
    /// config).
    pub fn set_encoding(&self, encoding: psf_guard_core::preview_format::PreviewEncoding) {
        *self.encoding.write().unwrap() = encoding;
    }

    /// How new previews will be encoded. Artifacts already cached keep the
    /// format they were written in — see `PreviewFormat::of_path`.
    pub fn encoding(&self) -> psf_guard_core::preview_format::PreviewEncoding {
        *self.encoding.read().unwrap()
    }

    pub fn set_color_default(&self, color: bool) {
        *self.color_default.write().unwrap() = color;
    }

    /// Whether a request that says nothing about colour gets it.
    pub fn color_default(&self) -> bool {
        *self.color_default.read().unwrap()
    }
}

/// The managers of the server's jobs. Each keeps the jobs of one kind: what
/// runs now, what waits, and what the last run left.
#[derive(Default)]
pub struct Jobs {
    /// Process-global, single-flight project stacking preview jobs. Full-frame
    /// stacking is memory intensive, so groups and databases share one permit.
    pub stack_previews:
        crate::server::stack_preview::StackPreviewManager<crate::server::state::AppState>,
    /// Refreshes of remembered stack previews waiting on new frames or grades.
    pub auto_stacks: crate::server::stack_preview::automatic::AutomaticStackRefresh,
    /// Workers that run tasks for this server, this server's own included,
    /// and the tasks waiting for one.
    pub workers: crate::server::workers::Workers,
    /// When each database's automatic import last ran, for the schedule.
    pub autoimport: crate::server::autoimport::AutoImportScheduler,
    /// Backups from Settings and on a schedule: the run under way and the
    /// last one.
    pub backups: crate::server::backup_job::BackupManager,
    /// Target Scheduler imports and the automatic copies of a catalog's
    /// file.
    pub ts_sync: crate::server::ts_sync::Manager,
    /// Runs waiting for their turn, across every database.
    pub wbpp_queue: crate::server::wbpp_queue::WbppQueue,
    /// The cleanup of old run folders when a volume fills.
    pub wbpp_storage: crate::server::wbpp_storage::Manager,
    /// The catalog jobs of this server, one per catalog of each kind.
    pub catalogs: crate::server::catalog_jobs::CatalogJobRegistry,
    /// Previews a person waits for, where the newest request wins.
    pub previews: crate::server::previews::Previews,
    /// What the storage passes keep between passes.
    pub cache_budget: crate::server::cache_budget::CacheBudget,
    /// What the jobs route keeps between polls.
    pub route_cache: crate::server::jobs::JobsCache,
}
