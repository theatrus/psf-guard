pub mod api;
pub mod databases;
pub mod handlers;
pub mod hosts;
pub mod jobs;
pub mod previews;
mod routes;
pub mod state;
#[cfg(test)]
mod tests;

use axum::{
    extract::DefaultBodyLimit,
    routing::{delete, get, post, put},
    Router,
};
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, trace::TraceLayer};

use psf_guard_web::embedded_static::serve_embedded_file;
use psf_guard_web::page_build::PageBuild;
use psf_guard_web::static_file_service::StaticFileService;

use crate::state::AppState;
use psf_guard_catalog::image_previews::PregenerationConfig;
use tokio::sync::oneshot;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Every database the server should load at startup. Empty means the
    /// server still runs (the UI shows an empty state).
    pub databases: Vec<psf_guard_core::db_registry::DbEntry>,
    pub static_dir: Option<String>,
    /// Storage folders the config file or command line fixes, and the
    /// default cache. Settings choose the rest.
    pub storage: psf_guard_core::config::StorageConfig,
    pub host: String,
    pub port: u16,
    pub pregeneration_config: PregenerationConfig,
    /// Path of the on-disk registry that mirrors `databases`. When set, the
    /// CRUD endpoints (`POST/PUT/DELETE /api/databases/...`) persist runtime
    /// changes here. `None` disables those endpoints.
    pub registry_path: Option<PathBuf>,
    /// Allow HTTP clients to mutate the configured database list. Off by
    /// default for CLI servers; Tauri always enables it.
    pub allow_database_management: bool,
    /// Director coordination store, separate from every catalog. `None` means
    /// the default file beside `registry_path` when database management is on.
    pub director_meta: Option<PathBuf>,
    /// Trust every session-less caller even on a routable bind address, so a
    /// server with no user accounts stays open the way a localhost server is.
    /// Off by default. Loopback binds are trusted without it.
    pub allow_anonymous_access: bool,
    /// Optional notice shown below the application header.
    pub site_banner: Option<psf_guard_core::config::SiteBannerConfig>,
    /// Optional browser/server authentication. Tauri always leaves this off.
    pub auth: Option<psf_guard_auth::ServerAuth>,
    /// Tuning policy for the parallel scans and background pre-generation.
    /// See `concurrency::WorkerPolicy`.
    pub worker_policy: psf_stacking::concurrency::WorkerPolicy,
    /// How generated previews are encoded. PNG unless the TOML `[server]`
    /// section asks for JPEG.
    pub preview_encoding: psf_guard_core::preview_format::PreviewEncoding,
    /// Whether previews default to colour.
    pub preview_color_default: bool,
    /// Keep a failed remote upload's staging file for inspection.
    pub keep_failed_uploads: bool,
    /// Where cloud forecasts come from, for the sites that take one.
    pub forecasts: psf_guard_core::config::ForecastsConfig,
    /// Process-global Seiza catalog configuration from the shared registry.
    pub astrometry_config: Option<psf_guard_quality::astrometry::AstrometryConfig>,
    /// The server's stop, when the caller wants to see what a stop waits
    /// for: the desktop app does, to say why a restart is taking long.
    /// `None` makes a new one.
    pub shutdown: Option<Arc<psf_guard_core::shutdown::Shutdown>>,
    /// The TOML file the server started with, which a backup copies.
    pub config_path: Option<PathBuf>,
}

pub async fn run_server_with_config(config: ServerConfig) -> anyhow::Result<()> {
    // Initialize tracing with environment-based filtering (for CLI mode)
    // Set RUST_LOG=debug for debug logs, RUST_LOG=info for info logs, etc.
    // Default to info level if no RUST_LOG is set
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::filter::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::filter::EnvFilter::new("info")),
        )
        .with_target(false) // Don't show module paths in logs
        .with_level(true) // Show log levels
        .with_thread_ids(false) // Don't show thread IDs for cleaner output
        .init();

    run_server_internal(config, None, None, None).await
}

/// Set once the first server of this process starts.
static SERVER_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Apply the process-wide settings the registry holds. The one place that
/// does, so the server and the desktop app start the same way and a restart
/// picks up what Settings saved. Runs before any catalog opens.
fn apply_registry_settings(registry: &psf_guard_core::db_registry::DbRegistry) {
    psf_stacking::calibration::configure(registry.calibration.as_ref());
    psf_guard_stack_preview::automatic::configure_from_registry(registry.stacking.as_ref());
    psf_guard_core::scoring_defaults::configure(registry.scoring.as_ref());
    psf_guard_quality::star_detection::configure(registry.star_detection.as_ref());
    psf_guard_stack_preview::cache_budget::configure(registry.storage.as_ref());
    psf_guard_installs::noise_model::configure(registry.noise_model.as_ref());
    psf_guard_installs::sky_map_admin::configure(registry.sky_maps.as_ref());
    psf_guard_core::alert_settings::configure(registry.alerts.as_ref());
}

/// Have this server's Seiza model runs lease their threads from the shared
/// budget when the job that waits for them holds none: a person's run at
/// `Interactive`, automatic work at `Viewed`. An automatic run also waits,
/// between tiles, while a person's work runs.
fn lease_noise_model_threads(state: &Arc<AppState>) {
    psf_guard_workers::workers::set_local_stack_channel(
        psf_guard_stack_preview::remote_channel::execute,
    );
    let waiting = Arc::downgrade(state);
    psf_guard_workers::workers::set_local_yield(Arc::new(move |stop| {
        if let Some(state) = waiting.upgrade() {
            state.wait_for_interactive_work_unless(
                std::time::Duration::from_millis(250),
                stop,
                |_| {},
            );
        }
    }));
    let state = Arc::downgrade(state);
    psf_guard_workers::workers::set_local_compute(Arc::new(move |person| {
        let Some(state) = state.upgrade() else {
            return psf_guard_workers::remote_work::Compute {
                threads: 1,
                hold: None,
            };
        };
        let priority = if person {
            psf_stacking::concurrency::Priority::Interactive
        } else {
            psf_stacking::concurrency::Priority::Viewed
        };
        let budget =
            psf_stacking::concurrency::plan_workers(None, &state.worker_policy(), priority, None);
        let lease = state.lease_workers(priority, budget.workers);
        psf_guard_workers::remote_work::Compute {
            threads: lease.workers,
            hold: Some(Box::new(lease)),
        }
    }));
}

/// Whether a caller with no session is trusted while the server has no user
/// accounts. Reaching a loopback server already means reaching the machine,
/// so it stays open. Any other address needs the operator to say so.
fn anonymous_access_is_trusted(host: &str, allow_anonymous_access: bool) -> bool {
    psf_guard_auth::host_is_loopback(host) || allow_anonymous_access
}

/// Refuse a network server that would hand out database management with no
/// login. Loopback servers — the desktop app, and local development — keep
/// working, as does a server whose operator asked for anonymous access.
fn check_management_needs_a_login(
    host: &str,
    allow_database_management: bool,
    anonymous_access_trusted: bool,
    has_users: bool,
) -> anyhow::Result<()> {
    if allow_database_management && !has_users && !anonymous_access_trusted {
        anyhow::bail!(
            "Database management on {host} needs a login. Add an editor with \
             `psf-guard users add <name> --role read-write` (pass the same \
             --registry you give the server), or bind the server to 127.0.0.1. \
             --allow-anonymous-access serves it to everyone instead."
        );
    }
    Ok(())
}

/// The `/api` router: every route, the MCP endpoint, and the JSON and
/// authorization layers.
pub fn api_router(state: Arc<AppState>) -> Router {
    let api_routes = routes::server_routes()
        .nest("/director/v1", psf_guard_director::routes())
        .merge(psf_guard_backup::job::routes::<AppState>())
        .merge(psf_guard_fusion::routes::routes::<AppState>())
        .merge(psf_guard_finished_pictures::routes::routes::<AppState>())
        .nest(
            "/workers/v1",
            psf_guard_workers::workers::routes::worker_routes::<AppState>(),
        )
        .merge(psf_guard_workers::workers::routes::settings_routes::<
            AppState,
        >())
        .nest("/db/{db_id}", routes::database_routes())
        .nest_service(
            "/mcp",
            psf_guard_mcp::service(Arc::clone(&state) as Arc<dyn psf_guard_mcp::McpHost>),
        )
        .layer(axum::middleware::from_fn(json_no_store))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            authorize_api,
        ))
        .with_state(Arc::clone(&state));
    // The MCP tools send their requests through this same router, as the
    // caller, so every gate the UI meets applies to an agent too.
    state.set_api_router(api_routes.clone());
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        state.set_runtime(runtime);
    }
    api_routes
}

async fn run_server_internal(
    config: ServerConfig,
    shutdown_rx: Option<oneshot::Receiver<()>>,
    listener: Option<psf_guard_web::listener::SharedTcpListener>,
    ready: Option<oneshot::Sender<()>>,
) -> anyhow::Result<()> {
    let anonymous_access_trusted =
        anonymous_access_is_trusted(&config.host, config.allow_anonymous_access);
    check_management_needs_a_login(
        &config.host,
        config.allow_database_management,
        anonymous_access_trusted,
        config.auth.is_some(),
    )?;

    let director_meta = psf_guard_director::resolve_meta_path(
        config.director_meta.as_deref(),
        config.registry_path.as_deref(),
    );
    psf_guard_director::validate_registry_separation(
        director_meta.as_deref(),
        config.registry_path.as_deref(),
    )?;
    let director = psf_guard_director::Service::configured_or_off(director_meta.as_deref());
    if let (Some(path), Some(_)) = (&director_meta, &director) {
        tracing::info!("Director meta store: {}", path.display());
    }

    tracing::info!("Starting PSF Guard server");
    tracing::info!(
        "Databases ({}):{}",
        config.databases.len(),
        config
            .databases
            .iter()
            .map(|d| format!("\n   - {} ({}): {}", d.name, d.id, d.db_path))
            .collect::<String>()
    );

    // Log pregeneration configuration
    if config.pregeneration_config.is_enabled() {
        let enabled_formats = config.pregeneration_config.enabled_formats();
        tracing::info!(
            "Background pre-generation enabled for: {} (cache expiry: {})",
            enabled_formats.join(", "),
            humantime::format_duration(config.pregeneration_config.cache_expiry)
        );
    } else {
        tracing::info!("Background pre-generation disabled");
    }

    // Settle the storage folders, moving files when a setting changed one,
    // before any database opens a folder below them.
    let storage_config = config.storage.clone();
    let registry_for_storage = config.registry_path.clone();
    // Only the first server of a process moves files: one restarted inside
    // the desktop app may still have the old one's background work writing.
    let allow_moves = !SERVER_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst);
    let startup_storage = tokio::task::spawn_blocking(move || {
        psf_guard_core::storage::prepare(
            &storage_config,
            registry_for_storage.as_deref(),
            allow_moves,
        )
    })
    .await?;
    for note in &startup_storage.notes {
        match note {
            psf_guard_core::storage::StorageNote::Moved(note) => tracing::info!("{note}"),
            psf_guard_core::storage::StorageNote::Problem(note) => tracing::warn!("{note}"),
        }
    }
    tracing::info!(
        "Cache directory: {}",
        psf_guard_core::storage::shown_with_full_path(&startup_storage.roots.cache)
    );
    tracing::info!(
        "Stack directory: {}",
        psf_guard_core::storage::shown_with_full_path(&startup_storage.roots.stacks)
    );
    tracing::info!(
        "Calibration master directory: {}",
        psf_guard_core::storage::shown_with_full_path(&startup_storage.roots.calibration)
    );
    // Read after the storage step, which may have recorded the folders.
    let registry = config
        .registry_path
        .as_deref()
        .and_then(|path| psf_guard_core::db_registry::DbRegistry::load_or_init(path).ok());
    if let Some(registry) = &registry {
        apply_registry_settings(registry);
    }

    // Create app state
    let state = match AppState::from_databases_with_astrometry(
        config.databases.clone(),
        startup_storage.roots.clone(),
        config.pregeneration_config.clone(),
        config.astrometry_config.clone(),
    ) {
        Ok(mut state) => {
            state.director = director;
            if let Some(shutdown) = &config.shutdown {
                state.shutdown = Arc::clone(shutdown);
            }
            tracing::info!("Application state initialized successfully");
            state.registry.set_path(config.registry_path.clone());
            state
                .jobs
                .backups
                .set_locations(config.config_path.clone(), director_meta.clone());
            state
                .access
                .set_database_management(config.allow_database_management);
            state.access.set_site_banner(config.site_banner.clone());
            state.set_forecast_client(psf_guard_director::forecast::ForecastClient::new(
                &config.forecasts,
            ));
            state.access.set_server_auth(config.auth.clone());
            if let (Some(auth), Some(registry_path)) = (&config.auth, &config.registry_path) {
                psf_guard_auth::preferences::forget_removed_users(auth, registry_path);
            }
            state.access.set_anonymous_trusted(anonymous_access_trusted);
            state.set_worker_policy(config.worker_policy);
            state.image_previews.set_encoding(config.preview_encoding);
            state
                .image_previews
                .set_color_default(config.preview_color_default);
            state.jobs.workers.configure(
                registry
                    .as_ref()
                    .and_then(|registry| registry.remote_workers.clone())
                    .unwrap_or_default(),
                startup_storage.roots.cache.join("workers"),
            );
            psf_guard_sync::remote_upload::configure_keep_failed_uploads(
                config.keep_failed_uploads,
            );
            if config.keep_failed_uploads {
                tracing::info!(
                    "keep_failed_uploads is on: a failed remote upload leaves its staged file \
                     in the receive directory for inspection"
                );
            }
            if let Some(banner) = &config.site_banner {
                tracing::info!("Site banner enabled: {}", banner.title);
            }
            if config.auth.is_some() {
                tracing::info!("Browser authentication enabled");
            } else if !anonymous_access_trusted {
                tracing::warn!(
                    "No user accounts, so {} answers 401 to every API request. Add one \
                     with `psf-guard users add <name> --role read-write` and restart, or \
                     bind the server to 127.0.0.1 to keep it on this machine. Remote sync \
                     and image upload keys keep working either way.",
                    config.host
                );
            } else if config.allow_anonymous_access
                && !psf_guard_auth::host_is_loopback(&config.host)
            {
                tracing::warn!(
                    "--allow-anonymous-access is ON with no user accounts. Everyone who \
                     can reach {} gets full editor access to every catalog. Add users and \
                     drop the flag as soon as you can.",
                    config.host
                );
            } else {
                tracing::info!(
                    "No user accounts; {} is a loopback server and stays open to this machine",
                    config.host
                );
            }
            state.set_storage_status(psf_guard_settings::storage::StorageStatus {
                config: config.storage.clone(),
                notes: startup_storage
                    .notes
                    .iter()
                    .map(|note| note.text().to_owned())
                    .collect(),
            });
            for (slug, from, to) in &startup_storage.calibration_moves {
                if let Some(ctx) = state.get_database(slug) {
                    psf_guard_core::storage::relocate::follow_master_rows(&ctx, from, to);
                }
            }
            // Shares chosen in Settings sit over the config file's.
            if let Some(registry) = &registry {
                state.apply_worker_settings(registry.workers.as_ref());
            }
            let policy = state.worker_policy();
            tracing::info!(
                "Worker ratios — interactive {:.2}, background {:.2} (of {} logical cores)",
                policy.interactive_ratio,
                policy.background_ratio,
                psf_stacking::concurrency::logical_cores()
            );
            report_preview_settings(&state, &config);
            if config.allow_database_management {
                if config.auth.is_some() {
                    tracing::warn!(
                        "Database management via HTTP is enabled for authenticated editors."
                    );
                } else {
                    tracing::warn!(
                        "Database management via HTTP is ENABLED with no login. Anyone \
                         who can reach {} can add/edit/remove configured databases.",
                        config.host
                    );
                }
            } else {
                tracing::info!(
                    "Database management via HTTP is disabled. Pass \
                     --allow-database-management to the server command to enable."
                );
            }
            Arc::new(state)
        }
        Err(e) => {
            tracing::error!("Failed to initialize server: {}", e);
            return Err(e);
        }
    };

    // Release feeds are process-global. Refresh once now and then every 24
    // hours; browser reloads only read this cache through the API.
    state.update_notices.refresh_in_background_if_stale();
    psf_guard_core::schedule::every(
        &state,
        "update notice",
        psf_guard_core::schedule::Every::period(psf_guard_web::update_notice::CACHE_TTL),
        |state| async move { state.update_notices.refresh_in_background_if_stale() },
    );
    psf_guard_stack_preview::wbpp_storage::spawn(&state);
    lease_noise_model_threads(&state);

    // For the job journal's last write at shutdown; the router takes `state`.
    let journal_state = Arc::clone(&state);

    // Remembered stack previews follow the catalog when the operator asked
    // for that; the scheduler idles otherwise.
    psf_guard_stack_preview::automatic::spawn(Arc::clone(&state));

    // Before the server takes requests: this removes uploads that ended
    // with the last run.
    {
        let state = Arc::clone(&state);
        let _ = tokio::task::spawn_blocking(move || {
            psf_guard_finished_pictures::job::server_started(&state);
        })
        .await;
    }

    // The queue from before a restart comes back, then the journal keeps it
    // from here on. Frames that arrived while the server was down reach
    // remembered previews through one check of every database, after the
    // usual settling delay; a check that finds nothing new starts nothing.
    // Fused projects are checked the same way.
    {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            psf_guard_stack_preview::journal::restore(&state).await;
            psf_guard_stack_preview::journal::spawn_writer(Arc::clone(&state));
            if psf_guard_stack_preview::automatic::policy().enabled {
                for ctx in state.all_databases() {
                    state.jobs.auto_stacks.touch_database(
                        &ctx.id,
                        psf_guard_stack_preview::automatic::RefreshReason::Sync,
                    );
                }
            }
            let _ = tokio::task::spawn_blocking(move || {
                psf_guard_fusion::job::server_started(&state);
            })
            .await;
        });
    }

    // Databases that asked for it import new frames on open and on schedule.
    psf_guard_catalog::autoimport::spawn(Arc::clone(&state));
    psf_guard_sync::ts_sync_run::spawn(Arc::clone(&state));
    // Periodic backups, when Settings turned them on.
    psf_guard_backup::job::spawn(Arc::clone(&state));
    psf_guard_fusion::job::spawn_sweep(&state);
    psf_guard_director::spawn_collaboration(Arc::clone(&state));
    psf_guard_director::spawn_site_forecasts(&state);
    psf_guard_director::spawn_night_plan_refresh(&state);
    psf_guard_director::spawn_tonights_plan_alerts(&state);

    // Each catalog's upkeep (query indexes, then readout modes) on its
    // runner, off the request path and before cache refreshes start
    // long-lived reads. A database added or changed later asks again
    // (`AppState::add_database`). Each step uses a short busy timeout, so a
    // writer holding the catalog wins and the step waits for the next
    // request.
    {
        let paths: Vec<String> = state
            .databases
            .read()
            .map(|databases| {
                databases
                    .values()
                    .map(|ctx| ctx.database_path.clone())
                    .collect()
            })
            .unwrap_or_default();
        for path in paths {
            psf_guard_catalog::catalog_upkeep::start(
                &state,
                &psf_guard_core::catalog::CatalogKey::of(&path),
            );
            // Frames imported before the catalog kept their sites: a rig
            // whose sites it reads is graded again and its flats planned
            // again as each chunk commits.
            psf_guard_calibration::frame_sites::queue(
                &state,
                &psf_guard_core::catalog::CatalogKey::of(&path),
            );
            psf_guard_calibration::quality::request(
                &state,
                &psf_guard_core::catalog::CatalogKey::of(&path),
            );
            // Only what is unfinished or stale: a catalog that is up to date
            // reads no pixels.
            psf_guard_calibration::flat_measure::queue(
                &state,
                &psf_guard_core::catalog::CatalogKey::of(&path),
                psf_stacking::calibration::flat_groups::job::Scope::everything(),
            );
        }
    }

    // Kick off a background cache refresh for every configured database.
    for ctx in state.all_databases() {
        let status = psf_guard_catalog::refresh::ensure_cache_available(&*ctx);
        match status {
            psf_guard_catalog::files::RefreshStatus::InProgressWait
            | psf_guard_catalog::files::RefreshStatus::InProgressServeStale => {
                tracing::info!("Cache refresh started at server startup (db={})", ctx.id);
            }
            psf_guard_catalog::files::RefreshStatus::NotNeeded => {
                tracing::info!("Cache is already available at startup (db={})", ctx.id);
            }
            psf_guard_catalog::files::RefreshStatus::NeedsRefresh => {
                tracing::warn!(
                    "Cache refresh needed but not started for db={} - this shouldn't happen",
                    ctx.id
                );
            }
        }
    }

    // Keep the cache's volume under its limit, culling previews first.
    psf_guard_stack_preview::cache_budget::spawn(&state);
    // Remove superseded stacks in every database, not only those building.
    psf_guard_stack_preview::spawn_janitor(&state);
    // Scan newly arrived frames where a database asks for it.
    psf_guard_catalog::quality_arrival::note_start(&state);
    psf_guard_catalog::alerts::note_start(&state);
    psf_guard_calibration::frame_sites::spawn_away_watch(&state);

    // Start preview pre-generation when the server was started with it on.
    psf_guard_catalog::preview_pregeneration::spawn(&state);
    // Start this server's own worker; it probes for rc-astro first.
    {
        let state = Arc::clone(&state);
        tokio::task::spawn_blocking(move || state.jobs.workers.refresh_local());
    }

    // Per-DB routes — nested under /api/db/{db_id}/.
    let api_routes = api_router(Arc::clone(&state));

    // Create main app with either embedded or filesystem static serving
    let app = if let Some(static_dir_path) = &config.static_dir {
        // Use filesystem static serving (for development) with proper MIME types
        let static_path = PathBuf::from(static_dir_path);
        let page = Arc::new(PageBuild::in_dir(static_path.clone()));
        let static_service = StaticFileService::new(static_path);

        tracing::info!("Serving static files from filesystem: {}", static_dir_path);

        Router::new()
            .nest("/api", api_routes)
            .fallback_service(static_service)
            .layer(axum::middleware::from_fn_with_state(
                page,
                psf_guard_web::page_build::stamp,
            ))
            .layer(
                ServiceBuilder::new()
                    .layer(TraceLayer::new_for_http())
                    .layer(CorsLayer::permissive()),
            )
    } else {
        // Use embedded static serving (for production)
        tracing::info!("Serving static files from embedded assets");

        Router::new()
            .nest("/api", api_routes)
            .fallback(serve_embedded_file)
            .layer(axum::middleware::from_fn_with_state(
                Arc::new(PageBuild::Embedded),
                psf_guard_web::page_build::stamp,
            ))
            .layer(
                ServiceBuilder::new()
                    .layer(TraceLayer::new_for_http())
                    .layer(CorsLayer::permissive()),
            )
    };

    // Create listener
    let listener = match listener {
        Some(listener) => listener,
        None => psf_guard_web::listener::SharedTcpListener::new(
            tokio::net::TcpListener::bind(format!("{}:{}", config.host, config.port)).await?,
        )?,
    };

    tracing::info!("Server listening on http://{}:{}", config.host, config.port);
    tracing::info!(
        "Environment: RUST_LOG={}",
        std::env::var("RUST_LOG").unwrap_or_else(|_| "info".to_string())
    );
    tracing::info!("Ready to serve requests!");
    if let Some(ready) = ready {
        let _ = ready.send(());
    }

    // Run server with optional graceful shutdown
    let stopping_state = Arc::clone(&journal_state);
    match shutdown_rx {
        Some(shutdown_rx) => {
            tracing::info!("Server started with graceful shutdown support");
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    shutdown_rx.await.ok();
                    tracing::info!("Graceful shutdown signal received");
                    begin_stop(&stopping_state);
                })
                .await?;
        }
        None => {
            // Ctrl+C and a service manager's SIGTERM end the server cleanly,
            // so the job journal gets its last word.
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    stop_signal().await;
                    tracing::info!("Stop signal received");
                    begin_stop(&stopping_state);
                })
                .await?;
        }
    }

    finish_stop(&journal_state).await;
    tracing::info!("Server shutdown completed");
    Ok(())
}

/// Tell background work the server is stopping: loops start nothing new,
/// and stack builds stop at their next checkpoint.
fn begin_stop(state: &AppState) {
    state.shutdown.begin();
    state.jobs.stack_previews.stop_for_shutdown();
}

/// Wait for the work in hand to finish, then leave the job journal for the
/// next start.
async fn finish_stop(state: &AppState) {
    // As a crash would leave it, in case something kills the process before
    // the work below finishes: a build still running counts as cut off.
    psf_guard_stack_preview::journal::write_now(state);
    state.shutdown.drained().await;
    // Builds that stopped at a checkpoint come back without counting as cut
    // off.
    psf_guard_stack_preview::journal::write_now(state);
}

/// Ctrl+C, or SIGTERM where there is one.
async fn stop_signal() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = interrupt => {}
        _ = terminate => {}
    }
}

pub async fn run_server_with_shutdown(
    config: ServerConfig,
    shutdown_rx: oneshot::Receiver<()>,
) -> anyhow::Result<()> {
    // Don't initialize tracing here - it should already be initialized by the first server or Tauri app
    run_server_internal(config, Some(shutdown_rx), None, None).await
}

/// Let a request reach the API if a paired Director plugin sent it, else
/// as psf-guard-auth decides from its session, token or loopback trust.
pub async fn authorize_api(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if request.method() != axum::http::Method::OPTIONS {
        let path = psf_guard_auth::api_path(request.uri().path());
        match psf_guard_director::pairing::authorize(
            &state,
            path,
            request.method(),
            request.headers(),
        )
        .await
        {
            Ok(true) => {
                let mut response = next.run(request).await;
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("no-store"),
                );
                return response;
            }
            Err(response) => return response,
            Ok(false) => {}
        }
    }
    psf_guard_auth::authorize(&*state, request, next).await
}

/// Desktop startup reserves its socket before opening the UI, and reports
/// readiness only once the API router and catalog state are ready.
pub async fn run_server_on_listener(
    config: ServerConfig,
    shutdown_rx: oneshot::Receiver<()>,
    listener: psf_guard_web::listener::SharedTcpListener,
    ready: oneshot::Sender<()>,
) -> anyhow::Result<()> {
    run_server_internal(config, Some(shutdown_rx), Some(listener), Some(ready)).await
}

/// Say what previews will be written as, and how much of the cache is in the
/// other format.
///
/// Changing the format leaves the old artifacts in place on purpose — the two
/// use different file names, so a change misses and regenerates rather than
/// serving one as the other, and changing back finds the originals valid. The
/// cost is that both sets sit on disk until somebody removes one, and an
/// operator who switched to JPEG for the disk space should be told that the
/// PNGs are still there rather than discovering it later.
fn report_preview_settings(state: &AppState, config: &ServerConfig) {
    let encoding = config.preview_encoding;
    tracing::info!(
        "Previews: {} ({}), colour {} by default",
        encoding.extension(),
        match encoding.format {
            psf_guard_core::preview_format::PreviewFormat::Png => "exact".to_string(),
            psf_guard_core::preview_format::PreviewFormat::Jpeg =>
                format!("lossy, quality {}", encoding.jpeg_quality),
        },
        if config.preview_color_default {
            "on"
        } else {
            "off"
        }
    );

    let stale = state
        .all_databases()
        .iter()
        .map(|ctx| stale_format_bytes(&ctx.cache_dir_path, encoding.format))
        .sum::<u64>();
    if stale > 0 {
        tracing::warn!(
            "{:.1} MiB of cached previews are in the other format and will \
             not be served or reused. Remove them if the disk matters.",
            stale as f64 / (1024.0 * 1024.0)
        );
    }
}

/// Bytes of cached preview artifacts that are *not* in the configured format.
fn stale_format_bytes(
    cache_dir: &std::path::Path,
    keeping: psf_guard_core::preview_format::PreviewFormat,
) -> u64 {
    psf_guard_core::storage::ENCODED_PREVIEW_CATEGORIES
        .iter()
        .flat_map(|category| std::fs::read_dir(cache_dir.join(category)))
        .flatten()
        .flatten()
        .filter(|entry| {
            psf_guard_core::preview_format::PreviewFormat::of_path(&entry.path()) != keeping
        })
        .filter_map(|entry| entry.metadata().ok().map(|meta| meta.len()))
        .sum()
}

/// Default JSON API responses to `Cache-Control: no-store` when the handler
/// set no policy of its own.
///
/// Analysis endpoints return sequence-relative scores that change whenever a
/// quality scan lands new evidence. Without a cache policy, an embedding
/// webview (the desktop app) may serve its own cached copy of one view's
/// request while another view fetches fresh — the same image then shows two
/// different scores depending on the page. Binary responses (previews,
/// thumbnails) keep their own explicit policies and are not touched.
async fn json_no_store(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut response = next.run(request).await;
    apply_json_no_store(&mut response);
    response
}

/// The policy itself, separated so it can be tested without a router.
fn apply_json_no_store(response: &mut axum::response::Response) {
    use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
    let is_json = response
        .headers()
        .get(CONTENT_TYPE)
        .is_some_and(|value| value.as_bytes().starts_with(b"application/json"));
    if is_json && !response.headers().contains_key(CACHE_CONTROL) {
        response.headers_mut().insert(
            CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
    }
}

#[cfg(test)]
mod cache_policy_tests {
    use super::apply_json_no_store;
    use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};

    fn response(content_type: &str) -> axum::response::Response {
        axum::response::Response::builder()
            .header(CONTENT_TYPE, content_type)
            .body(axum::body::Body::empty())
            .unwrap()
    }

    #[test]
    fn json_without_a_policy_becomes_no_store() {
        let mut r = response("application/json");
        apply_json_no_store(&mut r);
        assert_eq!(r.headers()[CACHE_CONTROL], "no-store");
    }

    #[test]
    fn explicit_policies_and_binary_responses_are_untouched() {
        let mut r = axum::response::Response::builder()
            .header(CONTENT_TYPE, "application/json")
            .header(CACHE_CONTROL, "max-age=5")
            .body(axum::body::Body::empty())
            .unwrap();
        apply_json_no_store(&mut r);
        assert_eq!(r.headers()[CACHE_CONTROL], "max-age=5");

        let mut image = response("image/png");
        apply_json_no_store(&mut image);
        assert!(!image.headers().contains_key(CACHE_CONTROL));
    }
}

#[cfg(test)]
mod startup_tests {
    use super::{anonymous_access_is_trusted, check_management_needs_a_login};

    /// The startup pair, as `run_server_internal` computes it: work out who a
    /// session-less caller is, then decide whether the server may start.
    fn start(host: &str, manage: bool, anonymous: bool, has_users: bool) -> anyhow::Result<bool> {
        let trusted = anonymous_access_is_trusted(host, anonymous);
        check_management_needs_a_login(host, manage, trusted, has_users)?;
        Ok(trusted)
    }

    #[test]
    fn a_network_server_cannot_offer_database_management_without_a_login() {
        let refusal = start("0.0.0.0", true, false, false).unwrap_err();
        assert!(refusal.to_string().contains("psf-guard users add"));

        // A login exists, so the editor gate applies as usual.
        assert!(start("0.0.0.0", true, false, true).is_ok());
        // No management asked for, so nothing to hand out.
        assert!(start("0.0.0.0", false, false, false).is_ok());
    }

    #[test]
    fn only_loopback_or_the_explicit_flag_trusts_a_caller_with_no_account() {
        // The desktop app and local development.
        assert!(start("127.0.0.1", true, false, false).unwrap());
        assert!(start("localhost", true, false, false).unwrap());
        // A network server stays closed until an operator says otherwise.
        assert!(!start("0.0.0.0", false, false, false).unwrap());
        // The operator said otherwise, so management may start too.
        assert!(start("0.0.0.0", true, true, false).unwrap());
    }
}
