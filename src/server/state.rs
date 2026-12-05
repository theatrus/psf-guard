use crate::cli::PregenerationConfig;
use crate::db_registry::DbEntry;
use crate::server::database_context::DatabaseContext;
use crate::server::slug::compute_default_slug;
use anyhow::Result;
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum RefreshStatus {
    /// No refresh needed, cache is fresh
    NotNeeded,
    /// Refresh in progress, serve stale data if available
    InProgressServeStale,
    /// Refresh in progress, no data available - frontend should wait/show loading
    InProgressWait,
    /// Cache is empty and no refresh in progress - need to start refresh
    NeedsRefresh,
}

/// Process-global server state.
///
/// All per-database work routes through entries in `databases`, keyed by slug.
/// Handlers reach a specific database via the `DbContext` extractor which
/// looks up by the `{db_id}` path segment.
pub struct AppState {
    /// The `/api` router, once built; the MCP tools send their requests
    /// through it as the caller.
    api_router: std::sync::OnceLock<axum::Router>,
    /// The server's async runtime, once it serves. Work threads enter it to
    /// start async work such as a quality scan.
    runtime: std::sync::OnceLock<tokio::runtime::Handle>,
    /// Canonical multi-DB state, keyed by slug.
    pub databases: RwLock<HashMap<String, Arc<DatabaseContext>>>,
    /// Pre-generation configuration (process-global).
    pub pregeneration_config: PregenerationConfig,
    /// The server's cache, stack and calibration folders; each database
    /// keeps a slug folder below every one.
    pub storage_roots: crate::server::storage::StorageRoots,
    /// Which folders the config file fixes, and what the start's folder move
    /// did, for Settings.
    pub storage_status: RwLock<StorageStatus>,
    /// Path to the on-disk database registry that mirrors `databases`. When
    /// set, the CRUD endpoints (`POST/PUT/DELETE /api/databases/...`) persist
    /// changes here. `None` disables the CRUD endpoints (e.g. in tests).
    pub registry_path: RwLock<Option<PathBuf>>,
    /// Startup-only opt-in. Never inferred from a catalog or the registry path.
    pub director: Option<Arc<crate::server::director::Service>>,
    /// Serializes read-modify-write cycles on the processing-setups file that
    /// sits beside the registry. The file is tiny; a mutex beats a cache.
    pub processing_setups_write: Mutex<()>,
    /// Serializes read-modify-write cycles on the user preferences file
    /// beside the registry, as for processing setups.
    pub user_preferences_write: Mutex<()>,
    /// Whether HTTP clients are allowed to call the database CRUD endpoints.
    /// Required *in addition to* `registry_path` being set, so an
    /// untrustworthy client cannot mutate the user's configuration even if
    /// the server has a registry to persist to.
    pub allow_database_management: RwLock<bool>,
    /// Optional plain-text notice displayed below the application header.
    pub site_banner: RwLock<Option<crate::config::SiteBannerConfig>>,
    /// Optional browser/server authentication. Tauri leaves this unset.
    pub server_auth: RwLock<Option<crate::server::auth::ServerAuth>>,
    /// Whether a caller without a session is trusted while no user accounts
    /// exist. True for a loopback bind — the desktop app and local
    /// development. False once the server listens on a routable address, so
    /// an open port cannot read or change a catalog without a login.
    pub anonymous_access_trusted: RwLock<bool>,
    /// Process-global 24-hour cache for the public release notice feeds.
    pub update_notices: crate::server::update_notice::UpdateNoticeManager,
    /// Asks the cloud forecast providers, for the sites that take a forecast.
    forecast_client: RwLock<crate::server::forecast::ForecastClient>,
    /// Tuning policy for the parallel scans and background pre-generation (see
    /// `concurrency::WorkerPolicy`). Process-global; sourced from the TOML
    /// `[server]` ratios, otherwise the compiled-in defaults.
    pub worker_policy: RwLock<crate::concurrency::WorkerPolicy>,
    /// The policy the server config file gave, before any shares chosen in
    /// Settings; what "use the default" goes back to.
    configured_worker_policy: RwLock<crate::concurrency::WorkerPolicy>,
    /// How generated previews are encoded. PNG unless the TOML `[server]`
    /// section asks for JPEG.
    pub preview_encoding: RwLock<crate::preview_format::PreviewEncoding>,
    /// Whether previews default to colour when a request does not say. Also
    /// decides which rendition background pre-generation warms, so the warmed
    /// cache and the default view stay the same artifact.
    pub preview_color_default: RwLock<bool>,
    /// Interactive (user-triggered) CPU-heavy jobs currently running,
    /// process-wide, each with a name a person reads. Background work reads
    /// this to yield: while any runs, pre-generation pauses so it doesn't
    /// compete for cores or memory with a scan the user is waiting on, and
    /// work that waits can say what it waits for. An `Arc` so an
    /// [`InteractiveJobGuard`] can remove its job on drop from a
    /// `spawn_blocking` task.
    active_interactive_jobs: Arc<InteractiveJobs>,
    /// The interactive and background worker budgets every CPU-heavy job
    /// leases its workers from (see [`crate::concurrency::WorkerBudgets`]).
    worker_budgets: Arc<crate::concurrency::WorkerBudgets>,
    /// Bounded, interactive-priority queue for on-demand preview / annotated
    /// PNG generation (see `preview_queue`). Process-global so total concurrent
    /// generation is bounded regardless of how many databases are loaded.
    pub preview_queue: crate::server::preview_queue::PreviewQueue,
    /// Process-global, single-flight project stacking preview jobs. Full-frame
    /// stacking is memory intensive, so groups and databases share one permit.
    pub stack_previews: crate::server::stack_preview::StackPreviewManager,
    /// Workers that run tasks for this server, this server's own included,
    /// and the tasks waiting for one.
    pub workers: crate::server::workers::Workers,
    /// Refreshes of remembered stack previews waiting on new frames or grades.
    pub auto_stacks: crate::server::stack_preview::automatic::AutomaticStackRefresh,
    /// When each database's automatic import last ran, for the schedule.
    pub autoimport: crate::server::autoimport::AutoImportScheduler,
    /// Backups from Settings and on a schedule: the run under way and the
    /// last one.
    pub backups: crate::server::backup_job::BackupManager,
    pub ts_sync: crate::server::ts_sync::Manager,
    /// WBPP runs waiting for PixInsight, across every database.
    pub wbpp_queue: crate::server::wbpp_queue::WbppQueue,
    pub wbpp_storage: crate::server::wbpp_storage::Manager,
    /// What the storage passes keep between passes.
    pub cache_budget: crate::server::cache_budget::CacheBudget,
    /// What the jobs route keeps between polls.
    pub jobs_cache: crate::server::jobs::JobsCache,
    /// The catalog jobs of this server, one per catalog of each kind.
    pub catalog_jobs: crate::server::catalog_jobs::CatalogJobRegistry,
    /// Previews a person waits for, where the newest request wins.
    pub previews: crate::server::previews::Previews,
    /// Process-global, single-flight Seiza catalog installation with progress
    /// that survives closing and reopening the Settings page.
    pub catalog_install: crate::server::catalog_install::CatalogInstallManager,
    /// The download of ONNX Runtime, the noise model or the sharpen model a
    /// person started.
    pub noise_model_downloads: crate::server::noise_model::NoiseModelDownloads,
    /// The offline sky map install a person started in Settings.
    pub sky_map_installs: crate::server::sky_map_admin::SkyMapInstalls,
    /// Durable, preview-first database transfer state.
    pub sync_previews: crate::server::sync_preview::SyncPreviewManager,
    /// Serializes guarded transfer applies so one preview cannot invalidate
    /// another between its stale check and transaction.
    pub sync_apply_lock: tokio::sync::Mutex<()>,
    /// Export bundles built for remote sync clients, capacity- and time-bound.
    pub remote_exports: crate::server::remote_sync::ExportStore,
    /// Long-running remote preview builds requested with `Prefer: respond-async`.
    pub remote_preview_jobs: crate::server::remote_sync::PreviewJobStore,
    /// Append-only record of remote sync actions, so an operator can tell
    /// afterwards which token-holder changed the scheduler database and when.
    pub remote_audit: crate::server::remote_audit::RemoteAuditLog,
    /// What N.I.N.A.'s sequence is doing, per database, as Sync reports it.
    pub sync_sequences: crate::server::sync_sequence::SyncSequenceStatuses,
    /// When each paired Sync client last called, and what it reported.
    pub sync_contacts: crate::server::rig_plugins::SyncContacts,
    /// Outstanding one-time pairing codes (see `server::pairing`).
    pub pairing: crate::server::pairing::PairingStore,
    /// PSF Studio connects waiting for approval, and link tickets (see
    /// `server::studio_connect`).
    pub studio_connects: crate::server::studio_connect::StudioConnects,
    /// Saves of Studio documents, one at a time (see
    /// `server::studio_documents`).
    pub studio_documents_write: std::sync::Mutex<()>,
    /// Moves of a database's Studio files to another folder, while they
    /// run (see `server::studio_home`).
    pub studio_home_moves: crate::server::studio_home::StudioHomeMoves,
    /// Serializes registry load-modify-save cycles. Every writer must hold
    /// it: the management CRUD routes and the pairing/revoke exchange all
    /// read the file, mutate, and save — two interleaved writers silently
    /// drop one write.
    pub registry_write: tokio::sync::Mutex<()>,
    /// Process-global Seiza catalogs and capability diagnostics. Catalogs are
    /// shared across databases and opened lazily on first use.
    pub astrometry: Arc<crate::astrometry::AstrometryContext>,
    /// Process-global orbital-element cache and satellite predictor. Network
    /// refresh is explicit; sequence grading consumes cached predictions only.
    pub satellites: Arc<crate::satellites::SatelliteContext>,
    /// This server's stop: background work reads it between units and holds
    /// it while a write must finish. Each server has its own, since the
    /// desktop app starts a new one in the same process.
    pub shutdown: Arc<crate::server::shutdown::Shutdown>,
}

/// The interactive jobs running now, oldest first, by the order they began.
#[derive(Default)]
pub struct InteractiveJobs {
    next: AtomicU64,
    running: Mutex<BTreeMap<u64, String>>,
    /// When the last interactive job ended, so background work can wait for
    /// a quiet moment rather than slip in between a person's jobs.
    last_ended: Mutex<Option<Instant>>,
}

/// What background work waits for when nothing more specific is known.
pub const INTERACTIVE_WORK: &str = "interactive work";

/// How long background work waits before it says it is waiting. A preview
/// takes a moment; a job that stepped aside for it is not worth listing as
/// waiting and then as running again.
pub const WAIT_NOTE_AFTER: Duration = Duration::from_secs(1);

/// RAII marker that an interactive CPU-heavy job is running. Registers the
/// job on creation and removes it on drop, so background work yields for
/// exactly the job's lifetime even if it panics.
pub struct InteractiveJobGuard {
    jobs: Arc<InteractiveJobs>,
    id: u64,
}

impl Drop for InteractiveJobGuard {
    fn drop(&mut self) {
        self.jobs
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.id);
        *self
            .jobs
            .last_ended
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
    }
}

#[derive(Clone)]
pub struct FileCheckCache {
    pub projects_with_files: HashMap<i32, bool>,
    pub project_latest_image_dates: HashMap<i32, i64>,
    pub targets_with_files: HashMap<i32, bool>,
    pub last_updated: Instant,
    pub cache_duration: Duration,
    pub refresh_in_progress: bool,
    pub has_initial_data: bool,
    pub refresh_progress: RefreshProgress,
    pub organization_revision: u64,
    /// The next refresh is one a person asked for, as Refresh does: the job
    /// line lists it under their work rather than as automatic.
    pub refresh_requested: bool,
}

#[derive(Clone, Debug)]
pub struct RefreshProgress {
    pub stage: RefreshStage,
    pub start_time: Option<Instant>,
    pub directories_total: usize,
    pub directories_processed: usize,
    pub current_directory_name: Option<String>,
    pub files_scanned: usize, // Files discovered during directory scanning
    pub projects_total: usize,
    pub projects_processed: usize,
    pub current_project_name: Option<String>,
    pub targets_total: usize,
    pub targets_processed: usize,
    pub files_found: usize,
    pub files_missing: usize,
    /// A person asked for this refresh. Otherwise it is automatic: the
    /// cache expired, or the server started.
    pub requested: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RefreshStage {
    Idle,
    InitializingDirectoryTree,
    LoadingProjects,
    ProcessingProjects,
    ProcessingTargets,
    UpdatingCache,
    Completed,
}

impl Default for RefreshProgress {
    fn default() -> Self {
        Self {
            stage: RefreshStage::Idle,
            start_time: None,
            directories_total: 0,
            directories_processed: 0,
            current_directory_name: None,
            files_scanned: 0,
            projects_total: 0,
            projects_processed: 0,
            current_project_name: None,
            targets_total: 0,
            targets_processed: 0,
            files_found: 0,
            files_missing: 0,
            requested: false,
        }
    }
}

impl RefreshProgress {
    pub fn start_refresh(&mut self) {
        *self = Self {
            stage: RefreshStage::InitializingDirectoryTree,
            start_time: Some(Instant::now()),
            ..Default::default()
        };
    }

    pub fn set_stage(&mut self, stage: RefreshStage) {
        self.stage = stage;
    }

    pub fn set_directories_info(&mut self, total: usize) {
        self.directories_total = total;
        self.directories_processed = 0;
    }

    pub fn process_directory(&mut self, directory_name: &str) {
        self.current_directory_name = Some(directory_name.to_string());
    }

    pub fn complete_directory(&mut self) {
        self.directories_processed += 1;
    }

    pub fn set_projects_info(&mut self, total: usize) {
        self.projects_total = total;
        self.projects_processed = 0;
        self.stage = RefreshStage::ProcessingProjects;
    }

    pub fn process_project(&mut self, project_name: &str) {
        self.current_project_name = Some(project_name.to_string());
    }

    pub fn complete_project(&mut self, has_files: bool, files_found: usize, files_missing: usize) {
        self.projects_processed += 1;
        if has_files {
            self.files_found += files_found;
            self.files_missing += files_missing;
        }
    }

    pub fn set_targets_info(&mut self, additional_targets: usize) {
        self.targets_total += additional_targets;
        if self.stage != RefreshStage::ProcessingTargets {
            self.stage = RefreshStage::ProcessingTargets;
        }
    }

    pub fn complete_target(&mut self, has_files: bool, files_found: usize, files_missing: usize) {
        self.targets_processed += 1;
        if has_files {
            self.files_found += files_found;
            self.files_missing += files_missing;
        }
    }

    pub fn complete_refresh(&mut self) {
        self.stage = RefreshStage::Completed;
        self.current_project_name = None;
        self.current_directory_name = None;
    }

    pub fn update_files_scanned(&mut self, files_scanned: usize) {
        self.files_scanned = files_scanned;
    }

    pub fn get_progress_percentage(&self) -> f32 {
        match self.stage {
            RefreshStage::Idle => 0.0,
            RefreshStage::InitializingDirectoryTree => {
                if self.directories_total > 0 {
                    2.0 + (self.directories_processed as f32 / self.directories_total as f32) * 8.0
                } else {
                    5.0
                }
            }
            RefreshStage::LoadingProjects => 10.0,
            RefreshStage::ProcessingProjects => {
                if self.projects_total > 0 {
                    15.0 + (self.projects_processed as f32 / self.projects_total as f32) * 50.0
                } else {
                    15.0
                }
            }
            RefreshStage::ProcessingTargets => {
                if self.targets_total > 0 {
                    65.0 + (self.targets_processed as f32 / self.targets_total as f32) * 25.0
                } else {
                    65.0
                }
            }
            RefreshStage::UpdatingCache => 95.0,
            RefreshStage::Completed => 100.0,
        }
    }

    pub fn get_elapsed_time(&self) -> Option<Duration> {
        self.start_time.map(|start| start.elapsed())
    }
}

impl Default for FileCheckCache {
    fn default() -> Self {
        Self::new()
    }
}

impl FileCheckCache {
    pub fn new() -> Self {
        Self {
            projects_with_files: HashMap::new(),
            project_latest_image_dates: HashMap::new(),
            targets_with_files: HashMap::new(),
            last_updated: Instant::now(),
            cache_duration: Duration::from_secs(60), // 1 minute cache
            refresh_in_progress: false,
            has_initial_data: false,
            refresh_progress: RefreshProgress::default(),
            organization_revision: 0,
            refresh_requested: false,
        }
    }

    pub fn is_expired(&self) -> bool {
        self.last_updated.elapsed() > self.cache_duration
    }

    pub fn clear(&mut self) {
        self.projects_with_files.clear();
        self.project_latest_image_dates.clear();
        self.targets_with_files.clear();
        self.last_updated = Instant::now();
        self.refresh_in_progress = false;
        self.has_initial_data = false;
        self.refresh_progress = RefreshProgress::default();
        self.refresh_requested = false;
    }

    pub fn mark_refresh_started(&mut self) {
        self.refresh_in_progress = true;
        self.refresh_progress.start_refresh();
        self.refresh_progress.requested = std::mem::take(&mut self.refresh_requested);
    }

    pub fn mark_refresh_completed(&mut self) {
        self.refresh_in_progress = false;
        // Only publication can mark data fresh. A completed refresh may have
        // failed or been discarded after catalog organization changed it.
        self.refresh_progress.complete_refresh();
    }

    pub fn should_serve_stale(&self) -> bool {
        // Serve stale data if we have initial data and refresh is in progress
        self.has_initial_data && self.refresh_in_progress
    }

    /// Fold one newly resolved image into an already initialized navigation
    /// cache without turning the discovery into a full refresh.
    pub fn record_resolved_image(
        &mut self,
        project_id: i32,
        target_id: i32,
        acquired_date: Option<i64>,
    ) {
        // A partial map must not masquerade as the initial full scan. The
        // running refresh will include the file through the directory tree,
        // or a later request will record it after initialization completes.
        if !self.has_initial_data {
            return;
        }
        self.projects_with_files.insert(project_id, true);
        self.targets_with_files.insert(target_id, true);
        if let Some(acquired_date) = acquired_date {
            self.project_latest_image_dates
                .entry(project_id)
                .and_modify(|latest| *latest = (*latest).max(acquired_date))
                .or_insert(acquired_date);
        }
        // Deliberately leave last_updated alone. One positive observation does
        // not make every other cached file check fresh.
    }

    pub fn get_refresh_status(&self) -> RefreshStatus {
        if self.refresh_in_progress {
            if self.has_initial_data {
                RefreshStatus::InProgressServeStale
            } else {
                RefreshStatus::InProgressWait
            }
        } else if !self.has_initial_data || self.is_expired() {
            RefreshStatus::NeedsRefresh
        } else {
            RefreshStatus::NotNeeded
        }
    }
}

/// What Settings needs to explain the storage folders in use.
#[derive(Debug, Clone)]
pub struct StorageStatus {
    pub config: crate::server::storage::StorageConfig,
    /// One line per folder this start moved or kept back.
    pub notes: Vec<String>,
}

impl StorageStatus {
    fn defaulting_to(cache: impl Into<PathBuf>) -> Self {
        Self {
            config: crate::server::storage::StorageConfig::defaulting_to(cache),
            notes: Vec::new(),
        }
    }
}

impl AppState {
    /// Keep the built `/api` router for in-process calls. Only the first
    /// call counts.
    pub fn set_api_router(&self, router: axum::Router) {
        let _ = self.api_router.set(router);
    }

    pub fn api_router(&self) -> Option<axum::Router> {
        self.api_router.get().cloned()
    }

    /// Keep the runtime the server runs on. Only the first call counts.
    pub fn set_runtime(&self, runtime: tokio::runtime::Handle) {
        let _ = self.runtime.set(runtime);
    }

    /// The runtime of the calling thread, or else the server's.
    pub fn runtime(&self) -> Option<tokio::runtime::Handle> {
        tokio::runtime::Handle::try_current()
            .ok()
            .or_else(|| self.runtime.get().cloned())
    }
}

impl AppState {
    /// Build state for N configured databases. Each entry opens its own
    /// SQLite connection; failures bubble up immediately.
    pub fn from_databases(
        databases: Vec<DbEntry>,
        roots: impl Into<crate::server::storage::StorageRoots>,
        pregeneration_config: PregenerationConfig,
    ) -> Result<Self> {
        Self::from_databases_with_astrometry(databases, roots, pregeneration_config, None)
    }

    /// Build state with optional process-global Seiza catalog configuration.
    pub fn from_databases_with_astrometry(
        databases: Vec<DbEntry>,
        roots: impl Into<crate::server::storage::StorageRoots>,
        pregeneration_config: PregenerationConfig,
        astrometry_config: Option<crate::astrometry::AstrometryConfig>,
    ) -> Result<Self> {
        let storage_roots = roots.into();
        let cache_dir = storage_roots.cache.clone();
        let astrometry_config = astrometry_config.unwrap_or_default();
        let satellites = crate::satellites::SatelliteContext::new(
            cache_dir.join("satellites"),
            astrometry_config.satellite_elements_path(),
        )
        .map_err(anyhow::Error::msg)?;
        let mut map = HashMap::with_capacity(databases.len());
        for entry in databases {
            let ctx = Arc::new(DatabaseContext::from_entry(&entry, storage_roots.clone())?);
            map.insert(entry.id, ctx);
        }

        Ok(Self {
            api_router: std::sync::OnceLock::new(),
            runtime: std::sync::OnceLock::new(),
            databases: RwLock::new(map),
            pregeneration_config,
            storage_status: RwLock::new(StorageStatus::defaulting_to(&storage_roots.cache)),
            storage_roots,
            registry_path: RwLock::new(None),
            director: None,
            processing_setups_write: Mutex::new(()),
            user_preferences_write: Mutex::new(()),
            allow_database_management: RwLock::new(false),
            site_banner: RwLock::new(None),
            server_auth: RwLock::new(None),
            anonymous_access_trusted: RwLock::new(true),
            update_notices: crate::server::update_notice::UpdateNoticeManager::default(),
            forecast_client: RwLock::new(crate::server::forecast::ForecastClient::default()),
            worker_policy: RwLock::new(crate::concurrency::WorkerPolicy::default()),
            configured_worker_policy: RwLock::new(crate::concurrency::WorkerPolicy::default()),
            preview_encoding: RwLock::new(crate::preview_format::PreviewEncoding::default()),
            preview_color_default: RwLock::new(true),
            active_interactive_jobs: Arc::default(),
            worker_budgets: Arc::default(),
            preview_queue: crate::server::preview_queue::PreviewQueue::default(),
            stack_previews: crate::server::stack_preview::StackPreviewManager::default(),
            workers: crate::server::workers::Workers::default(),
            auto_stacks: crate::server::stack_preview::automatic::AutomaticStackRefresh::default(),
            autoimport: crate::server::autoimport::AutoImportScheduler::default(),
            backups: crate::server::backup_job::BackupManager::default(),
            ts_sync: crate::server::ts_sync::Manager::default(),
            wbpp_queue: crate::server::wbpp_queue::WbppQueue::default(),
            wbpp_storage: crate::server::wbpp_storage::Manager::default(),
            cache_budget: crate::server::cache_budget::CacheBudget::default(),
            jobs_cache: crate::server::jobs::JobsCache::default(),
            catalog_jobs: crate::server::catalog_jobs::CatalogJobRegistry::default(),
            previews: crate::server::previews::Previews::default(),
            catalog_install: crate::server::catalog_install::CatalogInstallManager::default(),
            noise_model_downloads: crate::server::noise_model::NoiseModelDownloads::default(),
            sky_map_installs: crate::server::sky_map_admin::SkyMapInstalls::default(),
            sync_previews: crate::server::sync_preview::SyncPreviewManager::new(&cache_dir),
            sync_apply_lock: tokio::sync::Mutex::new(()),
            remote_exports: crate::server::remote_sync::ExportStore::new(),
            remote_preview_jobs: crate::server::remote_sync::PreviewJobStore::new(),
            remote_audit: crate::server::remote_audit::RemoteAuditLog::new(&cache_dir),
            sync_sequences: Default::default(),
            sync_contacts: crate::server::rig_plugins::SyncContacts::new(&cache_dir),
            pairing: crate::server::pairing::PairingStore::new(),
            studio_connects: crate::server::studio_connect::StudioConnects::new(),
            studio_documents_write: std::sync::Mutex::new(()),
            studio_home_moves: Default::default(),
            registry_write: tokio::sync::Mutex::new(()),
            astrometry: Arc::new(crate::astrometry::AstrometryContext::new(astrometry_config)),
            satellites: Arc::new(satellites),
            shutdown: crate::server::shutdown::Shutdown::new(),
        })
    }

    /// Attach the path of the on-disk registry that mirrors this state.
    /// Required (but not sufficient) for the CRUD endpoints to function — see
    /// also `set_allow_database_management`.
    pub fn set_registry_path(&self, path: Option<PathBuf>) {
        *self.registry_path.write().unwrap() = path;
    }

    pub fn set_server_auth(&self, auth: Option<crate::server::auth::ServerAuth>) {
        *self.server_auth.write().unwrap() = auth;
    }

    pub fn server_auth(&self) -> Option<crate::server::auth::ServerAuth> {
        self.server_auth.read().unwrap().clone()
    }

    /// Say whether a session-less caller is trusted while the server has no
    /// user accounts. Loopback servers set this true; a routable bind sets it
    /// false so the API answers 401 until an operator adds a user.
    pub fn set_anonymous_access_trusted(&self, trusted: bool) {
        *self.anonymous_access_trusted.write().unwrap() = trusted;
    }

    pub fn anonymous_access_trusted(&self) -> bool {
        *self.anonymous_access_trusted.read().unwrap()
    }

    /// Toggle the database CRUD endpoints. When false, mutating routes on
    /// `/api/databases` return 403.
    pub fn set_allow_database_management(&self, allow: bool) {
        *self.allow_database_management.write().unwrap() = allow;
    }

    pub fn database_management_allowed(&self) -> bool {
        *self.allow_database_management.read().unwrap()
    }

    pub fn set_forecast_client(&self, client: crate::server::forecast::ForecastClient) {
        *self.forecast_client.write().unwrap() = client;
    }

    pub fn forecast_client(&self) -> crate::server::forecast::ForecastClient {
        self.forecast_client.read().unwrap().clone()
    }

    pub fn set_site_banner(&self, banner: Option<crate::config::SiteBannerConfig>) {
        *self.site_banner.write().unwrap() = banner;
    }

    pub fn site_banner(&self) -> Option<crate::config::SiteBannerConfig> {
        self.site_banner.read().unwrap().clone()
    }

    /// Set the worker tuning policy (from the TOML `[server]` config). It
    /// is also the base that shares chosen in Settings apply over.
    pub fn set_worker_policy(&self, policy: crate::concurrency::WorkerPolicy) {
        *self.configured_worker_policy.write().unwrap() = policy;
        *self.worker_policy.write().unwrap() = policy;
    }

    /// The policy from the server config file, before Settings.
    pub fn configured_worker_policy(&self) -> crate::concurrency::WorkerPolicy {
        *self.configured_worker_policy.read().unwrap()
    }

    /// Put the shares chosen in Settings over the config file's policy, for
    /// every pool sized from now on.
    pub fn apply_worker_settings(&self, settings: Option<&crate::db_registry::WorkerSettings>) {
        let base = self.configured_worker_policy();
        *self.worker_policy.write().unwrap() =
            settings.map_or(base, |settings| settings.apply(base));
    }

    /// The worker tuning policy in effect.
    pub fn worker_policy(&self) -> crate::concurrency::WorkerPolicy {
        *self.worker_policy.read().unwrap()
    }

    /// Set how generated previews are encoded (from the TOML `[server]`
    /// config).
    pub fn set_preview_encoding(&self, encoding: crate::preview_format::PreviewEncoding) {
        *self.preview_encoding.write().unwrap() = encoding;
    }

    /// How new previews will be encoded. Artifacts already cached keep the
    /// format they were written in — see `PreviewFormat::of_path`.
    pub fn preview_encoding(&self) -> crate::preview_format::PreviewEncoding {
        *self.preview_encoding.read().unwrap()
    }

    pub fn set_storage_status(&self, status: StorageStatus) {
        *self.storage_status.write().unwrap() = status;
    }

    pub fn set_preview_color_default(&self, color: bool) {
        *self.preview_color_default.write().unwrap() = color;
    }

    /// Whether a request that says nothing about colour gets it.
    pub fn preview_color_default(&self) -> bool {
        *self.preview_color_default.read().unwrap()
    }

    /// Mark the start of an interactive CPU-heavy job (e.g. an occlusion
    /// scan). Hold the returned guard for the job's lifetime; background work
    /// yields while any guard is alive.
    /// Lease up to `wanted` workers from the shared budget for `priority`.
    /// Hold the lease for as long as the job runs that many workers.
    pub fn lease_workers(
        &self,
        priority: crate::concurrency::Priority,
        wanted: usize,
    ) -> crate::concurrency::WorkerLease {
        self.worker_budgets
            .lease(&self.worker_policy(), priority, wanted)
    }

    /// Workers leased at `priority` now.
    pub fn leased_workers(&self, priority: crate::concurrency::Priority) -> usize {
        self.worker_budgets.in_use(priority)
    }

    pub fn begin_interactive_job(&self) -> InteractiveJobGuard {
        self.begin_named_interactive_job(INTERACTIVE_WORK)
    }

    /// [`Self::begin_interactive_job`], named for the background work that
    /// waits on it: `a stack build` reads as "Waiting for a stack build".
    pub fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        let jobs = &self.active_interactive_jobs;
        let id = jobs.next.fetch_add(1, Ordering::SeqCst);
        jobs.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id, name.into());
        InteractiveJobGuard {
            jobs: Arc::clone(jobs),
            id,
        }
    }

    /// Whether any interactive CPU-heavy job is currently running. Background
    /// work checks this and pauses so it doesn't compete for cores or memory.
    pub fn interactive_job_active(&self) -> bool {
        !self
            .active_interactive_jobs
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty()
    }

    /// The name of the oldest interactive job running, which background
    /// work reports it waits for; `None` when none runs.
    pub fn interactive_job_name(&self) -> Option<String> {
        self.active_interactive_jobs
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .next()
            .cloned()
    }

    /// How long no interactive work has run: `None` while some runs, and
    /// `Duration::MAX` when none has run since the server started.
    pub fn interactive_quiet_for(&self) -> Option<Duration> {
        if self.interactive_job_active() {
            return None;
        }
        let ended = *self
            .active_interactive_jobs
            .last_ended
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(ended.map_or(Duration::MAX, |ended| ended.elapsed()))
    }

    /// Pretend the last interactive job ended `ago`, for a test of what
    /// waits for a quiet moment.
    #[cfg(test)]
    pub fn interactive_ended_ago(&self, ago: Duration) {
        *self.active_interactive_jobs.last_ended.lock().unwrap() = Some(Instant::now() - ago);
    }

    /// Block a background thread while interactive work runs, checking
    /// every `nap`. `note` hears what it waits for once the wait has lasted
    /// [`WAIT_NOTE_AFTER`] or the job it waits for changes, and `None` when
    /// it may go on, so a job's status can list it as waiting rather than
    /// running, but not for every passing preview. Returns false once the
    /// server is stopping.
    pub fn wait_for_interactive_work(&self, nap: Duration, note: impl FnMut(Option<&str>)) -> bool {
        self.wait_for_interactive_work_unless(nap, || false, note)
    }

    /// [`Self::wait_for_interactive_work`], ending early too once `stop`
    /// says so, so a job's own Stop works while it waits.
    pub fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        mut note: impl FnMut(Option<&str>),
    ) -> bool {
        let began = Instant::now();
        let mut noted: Option<String> = None;
        while let Some(name) = self.interactive_job_name() {
            if self.shutdown.is_stopping() || stop() {
                break;
            }
            if began.elapsed() >= WAIT_NOTE_AFTER && noted.as_deref() != Some(name.as_str()) {
                note(Some(&name));
                noted = Some(name);
            }
            std::thread::sleep(nap);
        }
        if noted.is_some() {
            note(None);
        }
        !self.shutdown.is_stopping()
    }

    /// Convenience constructor for a single database. Computes a default slug
    /// from the path. Used by callers that don't go through `DbRegistry`.
    pub fn new(
        db_path: String,
        image_dirs: Vec<String>,
        cache_dir: String,
        pregeneration_config: PregenerationConfig,
    ) -> Result<Self> {
        let slug = compute_default_slug(&db_path);
        let name = PathBuf::from(&db_path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Database".to_string());
        Self::from_databases(
            vec![DbEntry {
                ts_sync: None,
                id: slug,
                name,
                db_path,
                image_dirs,
                reject_archive: None,
                remote_image_upload: None,
                export_dir: None,
                process_dir: None,
                studio_dir: None,
                autoimport: None,
                scan_rules: None,
                analyze_new_frames: false,
                pair_calibrated_copies: true,
                scan_calibrated_copies: false,
                processing_overrides: None,
            }],
            cache_dir,
            pregeneration_config,
        )
    }

    /// Look up a database by slug.
    pub fn get_database(&self, slug: &str) -> Option<Arc<DatabaseContext>> {
        self.databases.read().unwrap().get(slug).cloned()
    }

    /// Serve `ctx` under its id, in place of any context there, and start
    /// its catalog's upkeep: query indexes, readout modes and pairing.
    pub fn add_database(self: &Arc<Self>, ctx: Arc<DatabaseContext>) {
        let path = ctx.database_path.clone();
        let id = ctx.id.clone();
        self.databases.write().unwrap().insert(id.clone(), ctx);
        crate::server::catalog_upkeep::start(self, &path);
        crate::server::alerts::note_database(self, &id);
    }

    /// Link every context of the catalog at `path` to this server, so a
    /// directory refresh the context finishes reaches this server's jobs.
    pub fn link_contexts(self: &Arc<Self>, path: &str) {
        for ctx in self.all_databases() {
            if ctx.database_path == path {
                ctx.server.attach(self);
            }
        }
    }

    /// Get every configured database context.
    pub fn all_databases(&self) -> Vec<Arc<DatabaseContext>> {
        self.databases.read().unwrap().values().cloned().collect()
    }
}

impl AppState {
    /// Create an AppState for integration testing with a pre-opened database connection.
    /// Skips file system validation (no image dirs or cache dir needed).
    #[doc(hidden)]
    pub fn new_for_test(conn: Connection) -> Self {
        let ctx = Arc::new(DatabaseContext::new_for_test(conn));
        let slug = ctx.id.clone();

        let mut databases = HashMap::new();
        databases.insert(slug, ctx);

        Self {
            api_router: std::sync::OnceLock::new(),
            runtime: std::sync::OnceLock::new(),
            databases: RwLock::new(databases),
            pregeneration_config: crate::cli::PregenerationConfig::default(),
            storage_roots: crate::server::storage::StorageRoots::single("/tmp/psf-guard-test"),
            storage_status: RwLock::new(StorageStatus::defaulting_to("/tmp/psf-guard-test")),
            registry_path: RwLock::new(None),
            director: None,
            processing_setups_write: Mutex::new(()),
            user_preferences_write: Mutex::new(()),
            allow_database_management: RwLock::new(false),
            site_banner: RwLock::new(None),
            server_auth: RwLock::new(None),
            anonymous_access_trusted: RwLock::new(true),
            update_notices: crate::server::update_notice::UpdateNoticeManager::default(),
            forecast_client: RwLock::new(crate::server::forecast::ForecastClient::default()),
            worker_policy: RwLock::new(crate::concurrency::WorkerPolicy::default()),
            configured_worker_policy: RwLock::new(crate::concurrency::WorkerPolicy::default()),
            preview_encoding: RwLock::new(crate::preview_format::PreviewEncoding::default()),
            preview_color_default: RwLock::new(true),
            active_interactive_jobs: Arc::default(),
            worker_budgets: Arc::default(),
            preview_queue: crate::server::preview_queue::PreviewQueue::default(),
            stack_previews: crate::server::stack_preview::StackPreviewManager::default(),
            workers: crate::server::workers::Workers::default(),
            auto_stacks: crate::server::stack_preview::automatic::AutomaticStackRefresh::default(),
            autoimport: crate::server::autoimport::AutoImportScheduler::default(),
            backups: crate::server::backup_job::BackupManager::default(),
            ts_sync: crate::server::ts_sync::Manager::default(),
            wbpp_queue: crate::server::wbpp_queue::WbppQueue::default(),
            wbpp_storage: crate::server::wbpp_storage::Manager::default(),
            cache_budget: crate::server::cache_budget::CacheBudget::default(),
            jobs_cache: crate::server::jobs::JobsCache::default(),
            catalog_jobs: crate::server::catalog_jobs::CatalogJobRegistry::default(),
            previews: crate::server::previews::Previews::default(),
            catalog_install: crate::server::catalog_install::CatalogInstallManager::default(),
            noise_model_downloads: crate::server::noise_model::NoiseModelDownloads::default(),
            sky_map_installs: crate::server::sky_map_admin::SkyMapInstalls::default(),
            sync_previews: crate::server::sync_preview::SyncPreviewManager::new(
                "/tmp/psf-guard-test",
            ),
            sync_apply_lock: tokio::sync::Mutex::new(()),
            remote_exports: crate::server::remote_sync::ExportStore::new(),
            remote_preview_jobs: crate::server::remote_sync::PreviewJobStore::new(),
            remote_audit: crate::server::remote_audit::RemoteAuditLog::new("/tmp/psf-guard-test"),
            sync_sequences: Default::default(),
            sync_contacts: crate::server::rig_plugins::SyncContacts::in_memory(),
            pairing: crate::server::pairing::PairingStore::new(),
            studio_connects: crate::server::studio_connect::StudioConnects::new(),
            studio_documents_write: std::sync::Mutex::new(()),
            studio_home_moves: Default::default(),
            registry_write: tokio::sync::Mutex::new(()),
            astrometry: Arc::new(crate::astrometry::AstrometryContext::default()),
            satellites: Arc::new(
                crate::satellites::SatelliteContext::new(
                    PathBuf::from("/tmp/psf-guard-test/satellites"),
                    None,
                )
                .expect("test satellite context"),
            ),
            shutdown: crate::server::shutdown::Shutdown::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state() -> AppState {
        AppState::new_for_test(Connection::open_in_memory().unwrap())
    }

    #[test]
    fn interactive_job_gauge_tracks_guard_lifetime() {
        let state = test_state();
        // No interactive work initially — background may run.
        assert!(!state.interactive_job_active());

        {
            let _guard = state.begin_interactive_job();
            // A live guard means background work should yield.
            assert!(state.interactive_job_active());
        }
        // Guard dropped -> gauge clears -> background may resume.
        assert!(!state.interactive_job_active());
    }

    #[test]
    fn site_banner_round_trips_through_state() {
        let state = test_state();
        assert!(state.site_banner().is_none());

        let banner = crate::config::SiteBannerConfig {
            title: "Demo site".into(),
            message: "Sample data".into(),
            link_text: None,
            link_url: None,
        };
        state.set_site_banner(Some(banner.clone()));
        assert_eq!(state.site_banner(), Some(banner));
    }

    #[test]
    fn interactive_job_gauge_nests() {
        // Concurrent scans (e.g. across databases) must both have to finish
        // before background work resumes; the gauge is a count, not a flag.
        let state = test_state();
        let g1 = state.begin_interactive_job();
        let g2 = state.begin_interactive_job();
        assert!(state.interactive_job_active());
        drop(g1);
        assert!(
            state.interactive_job_active(),
            "still active while one job remains"
        );
        drop(g2);
        assert!(!state.interactive_job_active());
    }

    #[test]
    fn interactive_jobs_are_named_oldest_first() {
        let state = test_state();
        assert_eq!(state.interactive_job_name(), None);
        let build = state.begin_named_interactive_job("a stack build");
        let preview = state.begin_named_interactive_job("a preview");
        assert_eq!(
            state.interactive_job_name().as_deref(),
            Some("a stack build")
        );
        drop(build);
        assert_eq!(state.interactive_job_name().as_deref(), Some("a preview"));
        drop(preview);
        assert_eq!(state.interactive_job_name(), None);
        let unnamed = state.begin_interactive_job();
        assert_eq!(
            state.interactive_job_name().as_deref(),
            Some(INTERACTIVE_WORK)
        );
        drop(unnamed);
    }

    #[test]
    fn background_work_hears_what_it_waits_for_and_when_it_may_go_on() {
        let state = std::sync::Arc::new(test_state());
        let person = state.begin_named_interactive_job("a stack build");
        let heard = std::sync::Arc::new(Mutex::new(Vec::<Option<String>>::new()));
        let waiter = {
            let state = std::sync::Arc::clone(&state);
            let heard = std::sync::Arc::clone(&heard);
            std::thread::spawn(move || {
                state.wait_for_interactive_work(Duration::from_millis(5), |name| {
                    heard.lock().unwrap().push(name.map(str::to_string));
                })
            })
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while heard.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "the wait never began");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            !waiter.is_finished(),
            "it waits while the person's job runs"
        );
        drop(person);
        assert!(waiter.join().unwrap(), "it goes on once the job ends");
        assert_eq!(
            *heard.lock().unwrap(),
            vec![Some("a stack build".to_string()), None]
        );
        // With nothing running, it neither waits nor says anything.
        assert!(
            state.wait_for_interactive_work(Duration::from_millis(5), |_| {
                panic!("nothing to wait for")
            })
        );
    }

    #[test]
    fn a_moment_of_interactive_work_is_waited_out_without_a_word() {
        let state = std::sync::Arc::new(test_state());
        assert_eq!(state.interactive_quiet_for(), Some(Duration::MAX));
        let preview = state.begin_named_interactive_job("a preview");
        assert_eq!(state.interactive_quiet_for(), None);
        let waiter = {
            let state = std::sync::Arc::clone(&state);
            std::thread::spawn(move || {
                state.wait_for_interactive_work(Duration::from_millis(5), |name| {
                    panic!("a passing preview was reported: {name:?}")
                })
            })
        };
        std::thread::sleep(WAIT_NOTE_AFTER / 4);
        drop(preview);
        assert!(waiter.join().unwrap());
        assert!(state.interactive_quiet_for().unwrap() < Duration::from_secs(5));
    }

    #[test]
    fn interactive_guard_decrements_even_on_panic() {
        // The whole point of the RAII guard: a panicking scan must not leave
        // the gauge stuck > 0 and permanently starve background pre-generation.
        let state = std::sync::Arc::new(test_state());
        let state2 = std::sync::Arc::clone(&state);
        let handle = std::thread::spawn(move || {
            let _guard = state2.begin_interactive_job();
            assert!(state2.interactive_job_active());
            panic!("scan blew up");
        });
        assert!(handle.join().is_err(), "thread should have panicked");
        assert!(
            !state.interactive_job_active(),
            "guard must decrement while unwinding"
        );
    }
}
