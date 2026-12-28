use crate::databases::database_context::DatabaseContext;
use anyhow::Result;
use psf_guard_catalog::image_previews::PregenerationConfig;
use psf_guard_core::db_registry::DbEntry;
use psf_guard_core::slug::compute_default_slug;
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

pub mod groups;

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
    pub databases: RwLock<HashMap<DatabaseId, Arc<DatabaseContext>>>,
    /// The server's cache, stack and calibration folders; each database
    /// keeps a slug folder below every one.
    pub storage_roots: psf_guard_core::config::StorageRoots,
    /// Which folders the config file fixes, and what the start's folder move
    /// did, for Settings.
    pub storage_status: RwLock<psf_guard_settings::storage::StorageStatus>,
    /// Startup-only opt-in. Never inferred from a catalog or the registry path.
    pub director: Option<Arc<psf_guard_director::Service>>,
    /// Process-global 24-hour cache for the public release notice feeds.
    pub update_notices: psf_guard_web::update_notice::UpdateNoticeManager,
    /// Asks the cloud forecast providers, for the sites that take a forecast.
    forecast_client: RwLock<psf_guard_director::forecast::ForecastClient>,
    /// The worker policy, the worker budgets jobs lease from, and the
    /// interactive jobs running now (see [`groups::Work`]).
    pub(crate) work: psf_guard_core::compute::Compute,
    /// How previews are encoded and warmed, and the queue that makes them
    /// on request (see [`psf_guard_catalog::image_previews::ImagePreviews`]).
    pub image_previews: psf_guard_catalog::image_previews::ImagePreviews,
    /// The managers of the server's jobs: stacks, workers, imports,
    /// backups, syncs and catalog jobs (see [`groups::Jobs`]).
    pub jobs: groups::Jobs,
    /// The registry file and the files beside it.
    pub registry: groups::RegistryFiles,
    /// Who may use the server, and the banner every visitor sees.
    pub access: psf_guard_auth::access::Access,
    /// Downloads and installs a person started in Settings.
    pub installs: psf_guard_installs::Installs,
    /// What the server keeps for PSF Studio.
    pub studio: psf_guard_studio_pictures::StudioState,
    /// Projects fused from several databases.
    pub fusion: psf_guard_fusion::host::Fusion<AppState>,
    /// Finished pictures that people added to projects.
    pub finished_pictures: psf_guard_finished_pictures::host::FinishedPictures<AppState>,
    /// Transfers between databases.
    pub transfers: groups::Transfers,
    /// Remote sync clients and the N.I.N.A. Sync plugin.
    pub remote: groups::RemoteClients,
    /// Process-global Seiza catalogs and capability diagnostics. Catalogs are
    /// shared across databases and opened lazily on first use.
    pub astrometry: Arc<psf_guard_quality::astrometry::AstrometryContext>,
    /// Process-global orbital-element cache and satellite predictor. Network
    /// refresh is explicit; sequence grading consumes cached predictions only.
    pub satellites: Arc<psf_guard_quality::satellites::SatelliteContext>,
    /// This server's stop: background work reads it between units and holds
    /// it while a write must finish. Each server has its own, since the
    /// desktop app starts a new one in the same process.
    pub shutdown: Arc<psf_guard_core::shutdown::Shutdown>,
}

use psf_guard_core::compute::InteractiveJobGuard;
use psf_stacking::ids::DatabaseId;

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
        roots: impl Into<psf_guard_core::config::StorageRoots>,
        pregeneration_config: PregenerationConfig,
    ) -> Result<Self> {
        Self::from_databases_with_astrometry(databases, roots, pregeneration_config, None)
    }

    /// Build state with optional process-global Seiza catalog configuration.
    pub fn from_databases_with_astrometry(
        databases: Vec<DbEntry>,
        roots: impl Into<psf_guard_core::config::StorageRoots>,
        pregeneration_config: PregenerationConfig,
        astrometry_config: Option<psf_guard_quality::astrometry::AstrometryConfig>,
    ) -> Result<Self> {
        let storage_roots = roots.into();
        let cache_dir = storage_roots.cache.clone();
        let astrometry_config = astrometry_config.unwrap_or_default();
        let satellites = psf_guard_quality::satellites::SatelliteContext::new(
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
            storage_status: RwLock::new(psf_guard_settings::storage::StorageStatus::defaulting_to(
                &storage_roots.cache,
            )),
            fusion: psf_guard_fusion::host::Fusion::new(storage_roots.clone()),
            finished_pictures: Default::default(),
            storage_roots,
            director: None,
            update_notices: psf_guard_web::update_notice::UpdateNoticeManager::default(),
            forecast_client: RwLock::new(psf_guard_director::forecast::ForecastClient::default()),
            work: psf_guard_core::compute::Compute::default(),
            image_previews: psf_guard_catalog::image_previews::ImagePreviews::new(
                pregeneration_config,
            ),
            jobs: groups::Jobs::default(),
            registry: groups::RegistryFiles::default(),
            access: psf_guard_auth::access::Access::default(),
            installs: psf_guard_installs::Installs::default(),
            studio: psf_guard_studio_pictures::StudioState::default(),
            transfers: groups::Transfers::new(&cache_dir),
            remote: groups::RemoteClients::new(&cache_dir),
            astrometry: Arc::new(psf_guard_quality::astrometry::AstrometryContext::new(
                astrometry_config,
            )),
            satellites: Arc::new(satellites),
            shutdown: psf_guard_core::shutdown::Shutdown::new(),
        })
    }

    pub fn set_forecast_client(&self, client: psf_guard_director::forecast::ForecastClient) {
        *self.forecast_client.write().unwrap() = client;
    }

    pub fn forecast_client(&self) -> psf_guard_director::forecast::ForecastClient {
        self.forecast_client.read().unwrap().clone()
    }

    /// Set the worker tuning policy (from the TOML `[server]` config). It
    /// is also the base that shares chosen in Settings apply over.
    pub fn set_worker_policy(&self, policy: psf_stacking::concurrency::WorkerPolicy) {
        self.work.set_worker_policy(policy);
    }

    /// The policy from the server config file, before Settings.
    pub fn configured_worker_policy(&self) -> psf_stacking::concurrency::WorkerPolicy {
        self.work.configured_worker_policy()
    }

    /// Put the shares chosen in Settings over the config file's policy, for
    /// every pool sized from now on.
    pub fn apply_worker_settings(
        &self,
        settings: Option<&psf_guard_core::db_registry::WorkerSettings>,
    ) {
        self.work.apply_worker_settings(settings);
    }

    /// The worker tuning policy in effect.
    pub fn worker_policy(&self) -> psf_stacking::concurrency::WorkerPolicy {
        self.work.worker_policy()
    }

    pub fn set_storage_status(&self, status: psf_guard_settings::storage::StorageStatus) {
        *self.storage_status.write().unwrap() = status;
    }

    /// Lease up to `wanted` workers from the shared budget for `priority`.
    /// Hold the lease for as long as the job runs that many workers.
    pub fn lease_workers(
        &self,
        priority: psf_stacking::concurrency::Priority,
        wanted: usize,
    ) -> psf_stacking::concurrency::WorkerLease {
        self.work.lease_workers(priority, wanted)
    }

    /// Workers leased at `priority` now.
    pub fn leased_workers(&self, priority: psf_stacking::concurrency::Priority) -> usize {
        self.work.leased_workers(priority)
    }

    /// Mark the start of an interactive CPU-heavy job (e.g. an occlusion
    /// scan). Hold the returned guard for the job's lifetime; background
    /// work yields while any guard is alive.
    pub fn begin_interactive_job(&self) -> InteractiveJobGuard {
        self.work.begin_interactive_job()
    }

    /// [`Self::begin_interactive_job`], named for the background work that
    /// waits on it: `a stack build` reads as "Waiting for a stack build".
    pub fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        self.work.begin_named_interactive_job(name)
    }

    /// Whether any interactive CPU-heavy job is currently running. Background
    /// work checks this and pauses so it doesn't compete for cores or memory.
    pub fn interactive_job_active(&self) -> bool {
        self.work.interactive_job_active()
    }

    /// The name of the oldest interactive job running, which background
    /// work reports it waits for; `None` when none runs.
    pub fn interactive_job_name(&self) -> Option<String> {
        self.work.interactive_job_name()
    }

    /// How long no interactive work has run: `None` while some runs, and
    /// `Duration::MAX` when none has run since the server started.
    pub fn interactive_quiet_for(&self) -> Option<Duration> {
        self.work.interactive_quiet_for()
    }

    /// Pretend the last interactive job ended `ago`, for a test of what
    /// waits for a quiet moment.
    #[cfg(test)]
    pub fn interactive_ended_ago(&self, ago: Duration) {
        self.work.pretend_interactive_ended_ago(ago);
    }

    /// Block a background thread while interactive work runs, checking
    /// every `nap` (see [`psf_guard_core::compute::Compute`]). Returns
    /// false once the server is stopping.
    pub fn wait_for_interactive_work(&self, nap: Duration, note: impl FnMut(Option<&str>)) -> bool {
        self.wait_for_interactive_work_unless(nap, || false, note)
    }

    /// [`Self::wait_for_interactive_work`], ending early too once `stop`
    /// says so, so a job's own Stop works while it waits.
    pub fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool {
        self.work.wait_for_interactive_work_unless(
            nap,
            || self.shutdown.is_stopping() || stop(),
            note,
        );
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
                id: slug.into(),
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
    /// The open database with id `slug`: a [`DatabaseId`],
    /// or text such as a sync endpoint that names a catalog.
    pub fn get_database<Q>(&self, slug: &Q) -> Option<Arc<DatabaseContext>>
    where
        DatabaseId: std::borrow::Borrow<Q>,
        Q: std::hash::Hash + Eq + ?Sized,
    {
        self.databases.read().unwrap().get(slug).cloned()
    }

    /// A context of the catalog with key `key`. Contexts on one file share
    /// their caches and jobs, so any of them serves.
    pub fn database_with_key(&self, key: &str) -> Option<Arc<DatabaseContext>> {
        self.databases
            .read()
            .unwrap()
            .values()
            .find(|ctx| ctx.key().as_str() == key)
            .cloned()
    }

    /// Serve `ctx` under its id, in place of any context there, and start
    /// its catalog's upkeep: query indexes, readout modes and pairing.
    pub fn add_database(self: &Arc<Self>, ctx: Arc<DatabaseContext>) {
        let key = ctx.key();
        let id = ctx.id.clone();
        self.databases.write().unwrap().insert(id.clone(), ctx);
        psf_guard_catalog::catalog_upkeep::start(self, &key);
        psf_guard_catalog::alerts::note_database(self, &id);
        psf_guard_fusion::job::rig_opened(self, &id);
    }

    /// Link every context of `catalog` to this server, so a
    /// directory refresh the context finishes reaches this server's jobs.
    pub fn link_contexts(self: &Arc<Self>, catalog: &psf_guard_core::catalog::CatalogKey) {
        for ctx in self.all_databases() {
            if ctx.key() == *catalog {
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
            storage_roots: psf_guard_core::config::StorageRoots::single("/tmp/psf-guard-test"),
            storage_status: RwLock::new(psf_guard_settings::storage::StorageStatus::defaulting_to(
                "/tmp/psf-guard-test",
            )),
            director: None,
            update_notices: psf_guard_web::update_notice::UpdateNoticeManager::default(),
            forecast_client: RwLock::new(psf_guard_director::forecast::ForecastClient::default()),
            work: psf_guard_core::compute::Compute::default(),
            image_previews: psf_guard_catalog::image_previews::ImagePreviews::new(
                psf_guard_catalog::image_previews::PregenerationConfig::default(),
            ),
            jobs: groups::Jobs::default(),
            registry: groups::RegistryFiles::default(),
            access: psf_guard_auth::access::Access::default(),
            installs: psf_guard_installs::Installs::default(),
            studio: psf_guard_studio_pictures::StudioState::default(),
            fusion: psf_guard_fusion::host::Fusion::new("/tmp/psf-guard-test"),
            finished_pictures: Default::default(),
            transfers: groups::Transfers::new("/tmp/psf-guard-test"),
            remote: groups::RemoteClients::new_for_test("/tmp/psf-guard-test"),
            astrometry: Arc::new(psf_guard_quality::astrometry::AstrometryContext::default()),
            satellites: Arc::new(
                psf_guard_quality::satellites::SatelliteContext::new(
                    PathBuf::from("/tmp/psf-guard-test/satellites"),
                    None,
                )
                .expect("test satellite context"),
            ),
            shutdown: psf_guard_core::shutdown::Shutdown::new(),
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
    fn site_banner_round_trips_through_state() {
        let state = test_state();
        assert!(state.access.site_banner().is_none());

        let banner = psf_guard_core::config::SiteBannerConfig {
            title: "Demo site".into(),
            message: "Sample data".into(),
            link_text: None,
            link_url: None,
        };
        state.access.set_site_banner(Some(banner.clone()));
        assert_eq!(state.access.site_banner(), Some(banner));
    }

    #[test]
    fn a_wait_for_interactive_work_ends_when_the_server_stops() {
        let state = std::sync::Arc::new(test_state());
        let _person = state.begin_named_interactive_job("a stack build");
        let waiter = {
            let state = std::sync::Arc::clone(&state);
            std::thread::spawn(move || {
                state.wait_for_interactive_work(Duration::from_millis(5), |_| {})
            })
        };
        state.shutdown.begin();
        assert!(!waiter.join().unwrap(), "a stopping server ends the wait");
    }
}
