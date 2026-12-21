//! Small traits for what every feature reaches in the server that runs
//! it. A feature asks for the ones it uses, beside a short trait of its
//! own; the server implements each once.

use std::sync::Arc;
use std::time::Duration;

use psf_stacking::concurrency::{Priority, WorkerLease, WorkerPolicy};

/// The name of a person's work that names nothing more specific.
pub const INTERACTIVE_WORK: &str = "interactive work";

/// Work a person started, which automatic work waits for.
pub trait InteractiveWork: Send + Sync + 'static {
    /// Held while work a person started runs.
    type Guard: Send + Sync + 'static;

    /// Mark work a person started, under the name the job line shows:
    /// `a stack build` reads as "Waiting for a stack build".
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> Self::Guard;

    /// [`Self::begin_named_interactive_job`] under [`INTERACTIVE_WORK`].
    fn begin_interactive_job(&self) -> Self::Guard {
        self.begin_named_interactive_job(INTERACTIVE_WORK)
    }

    /// Whether work a person started runs now.
    fn interactive_job_active(&self) -> bool;

    /// The name of the person's work that runs now.
    fn interactive_job_name(&self) -> Option<String>;

    /// How long no person's work has run, or `None` while some runs.
    fn interactive_quiet_for(&self) -> Option<Duration>;

    /// Wait while a person's work runs, checking every `nap` and calling
    /// `note` with what is waited for. False when the server stops.
    fn wait_for_interactive_work(&self, nap: Duration, note: impl FnMut(Option<&str>)) -> bool;

    /// [`Self::wait_for_interactive_work`], ending early when `stop` turns
    /// true.
    fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool;
}

/// The server's share of the computer's threads.
pub trait ComputeBudget: Send + Sync + 'static {
    /// How many threads work may use, from Settings.
    fn worker_policy(&self) -> WorkerPolicy;

    /// Lease up to `wanted` threads at `priority`, for as long as the
    /// lease is held.
    fn lease_workers(&self, priority: Priority, wanted: usize) -> WorkerLease;
}

/// The server's stop and runtime.
pub trait ServerRuntime: Send + Sync + 'static {
    /// The server's stop.
    fn shutdown(&self) -> &Arc<crate::shutdown::Shutdown>;
    /// The server's runtime, for work started outside it.
    fn runtime(&self) -> Option<tokio::runtime::Handle>;
}

/// Catalogs whose directory refreshes the server hears about.
pub trait CatalogWatch: Send + Sync + 'static {
    /// Have the catalog at `key` tell this server when its directory
    /// refresh finishes, so work that follows the catalog's files, such as
    /// calibration health and pairing calibrated copies, sees files that
    /// turned up, went or moved.
    fn watch_catalog(self: &Arc<Self>, key: &crate::catalog::CatalogKey)
    where
        Self: Sized;
}

/// Settings every feature reads from the server.
pub trait ServerSettings: Send + Sync + 'static {
    /// Plate solving, its catalogs and their settings.
    fn astrometry(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryContext>;
    /// Whether this server lets people add, change and remove databases.
    fn database_management_allowed(&self) -> bool;
    /// A 403 that explains how to allow database management, unless this
    /// server allows it.
    fn require_database_management(&self) -> Result<(), psf_guard_api::error::AppError>;
    /// The registry file the server was started with, if any.
    fn registry_path(&self) -> Option<std::path::PathBuf>;
    /// The lock every edit of the registry file holds.
    fn registry_lock(&self) -> &crate::db_registry::RegistryLock;
}

/// The server's registry file: a 400 when the server keeps no registry.
pub fn require_registry_path<S: ServerSettings + ?Sized>(
    state: &S,
) -> Result<std::path::PathBuf, psf_guard_api::error::AppError> {
    state.registry_path().ok_or_else(|| {
        psf_guard_api::error::AppError::BadRequest(
            "database registry persistence is not configured for this server".into(),
        )
    })
}

/// Load the registry, let `change` edit it, and save it. The registry write
/// lock is held throughout, so two settings saves never lose one another's
/// edit. An error from `change` saves nothing.
pub async fn update_registry<S: ServerSettings + ?Sized, T>(
    state: &S,
    change: impl FnOnce(
        &mut crate::db_registry::DbRegistry,
    ) -> Result<T, psf_guard_api::error::AppError>,
) -> Result<T, psf_guard_api::error::AppError> {
    use psf_guard_api::error::AppError;
    let path = require_registry_path(state)?;
    let _registry_guard = state.registry_lock().lock().await;
    let mut registry = crate::db_registry::DbRegistry::load_or_init(&path)
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    let value = change(&mut registry)?;
    registry
        .save(&path)
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    Ok(value)
}

/// A shared server is a server, so a helper that takes `&S` takes the
/// `&Arc<S>` a route holds.
impl<H: InteractiveWork> InteractiveWork for Arc<H> {
    type Guard = H::Guard;

    fn begin_named_interactive_job(&self, name: impl Into<String>) -> Self::Guard {
        (**self).begin_named_interactive_job(name)
    }
    fn interactive_job_active(&self) -> bool {
        (**self).interactive_job_active()
    }
    fn interactive_job_name(&self) -> Option<String> {
        (**self).interactive_job_name()
    }
    fn interactive_quiet_for(&self) -> Option<Duration> {
        (**self).interactive_quiet_for()
    }
    fn wait_for_interactive_work(&self, nap: Duration, note: impl FnMut(Option<&str>)) -> bool {
        (**self).wait_for_interactive_work(nap, note)
    }
    fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool {
        (**self).wait_for_interactive_work_unless(nap, stop, note)
    }
}

impl<H: ComputeBudget> ComputeBudget for Arc<H> {
    fn worker_policy(&self) -> WorkerPolicy {
        (**self).worker_policy()
    }
    fn lease_workers(&self, priority: Priority, wanted: usize) -> WorkerLease {
        (**self).lease_workers(priority, wanted)
    }
}

impl<H: ServerRuntime> ServerRuntime for Arc<H> {
    fn shutdown(&self) -> &Arc<crate::shutdown::Shutdown> {
        (**self).shutdown()
    }
    fn runtime(&self) -> Option<tokio::runtime::Handle> {
        (**self).runtime()
    }
}

impl<H: ServerSettings> ServerSettings for Arc<H> {
    fn astrometry(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryContext> {
        (**self).astrometry()
    }
    fn database_management_allowed(&self) -> bool {
        (**self).database_management_allowed()
    }
    fn require_database_management(&self) -> Result<(), psf_guard_api::error::AppError> {
        (**self).require_database_management()
    }
    fn registry_path(&self) -> Option<std::path::PathBuf> {
        (**self).registry_path()
    }
    fn registry_lock(&self) -> &crate::db_registry::RegistryLock {
        H::registry_lock(self)
    }
}

/// The server's image previews: how it encodes them, and its queue of
/// previews to draw.
pub trait PreviewQueue: Send + Sync + 'static {
    /// How the server encodes image previews.
    fn preview_encoding(&self) -> crate::preview_format::PreviewEncoding;
    /// Whether the preview at `cache_path` of the frame at `source_path` is
    /// ready, being drawn or failed; `None` when it is not queued.
    fn preview_status(
        &self,
        cache_path: &std::path::Path,
        source_path: &std::path::Path,
    ) -> Option<crate::preview_generation::GenerationStatus>;
    /// Queues a calibration master's preview to be drawn.
    fn queue_master_preview(self: &Arc<Self>, preview: crate::preview_generation::MasterPreview);
}
