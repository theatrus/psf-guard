//! Owned TS imports and automatic file sync, on [`CatalogJobs`]: one runner
//! per catalog for its sync, and one for imports, which run one at a time.
//! HTTP handlers only enqueue imports. File copies use SQLite's online
//! backup API.

use crate::host::{SyncCatalog as _, TsSyncHost};
use anyhow::{Context, Result};
use axum::{
    extract::{Path as UrlPath, State},
    http::StatusCode,
    Json,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::host::{
    require_registry_path, InteractiveWork as _, ServerRuntime as _, ServerSettings as _,
};
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_guard_core::{
    db_registry::{DbEntry, DbRegistry},
    ts_sync_settings::Settings,
};
use psf_stacking::ids::DatabaseId;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "TsSyncJob")]
pub struct Job {
    #[serde(skip)]
    priority: psf_stacking::concurrency::Priority,
    pub stopping: bool,
    pub waiting_for: Option<String>,
    pub started_at: i64,
    pub id: String,
    pub catalog_id: Option<DatabaseId>,
    pub name: String,
    pub running: bool,
    pub automatic: bool,
    pub source_connected: bool,
    pub stage: String,
    pub pages_done: u64,
    pub pages_total: u64,
    pub error: Option<String>,
    pub report: Option<crate::ts_sync::Report>,
}

#[derive(Default)]
pub struct Manager {
    jobs: Mutex<HashMap<String, Job>>,
}

impl Manager {
    /// Changes job `id`, if the manager has it.
    pub fn update(&self, id: &str, change: impl FnOnce(&mut Job)) {
        if let Some(job) = self.jobs.lock().unwrap().get_mut(id) {
            change(job);
        }
    }
    /// Starts job `key`: `None` when it already runs, or when `key` is an
    /// import and another import runs.
    pub fn begin(
        &self,
        key: String,
        catalog_id: Option<DatabaseId>,
        name: String,
        automatic: bool,
    ) -> Option<Job> {
        let mut jobs = self.jobs.lock().unwrap();
        if key.starts_with("import:")
            && jobs
                .values()
                .any(|j| j.running && j.id.starts_with("import:"))
        {
            return None;
        }
        if jobs.get(&key).is_some_and(|job| job.running) {
            return None;
        }
        jobs.retain(|_, job| job.running || job.catalog_id.is_some());
        let job = Job {
            priority: if automatic {
                psf_stacking::concurrency::Priority::Background
            } else {
                psf_stacking::concurrency::Priority::Interactive
            },
            stopping: false,
            waiting_for: None,
            started_at: chrono::Utc::now().timestamp_millis(),
            id: key.clone(),
            catalog_id,
            name,
            running: true,
            automatic,
            source_connected: true,
            stage: "copying".into(),
            pages_done: 0,
            pages_total: 0,
            error: None,
            report: None,
        };
        jobs.insert(key, job.clone());
        Some(job)
    }
    /// Records how job `id` ended.
    pub fn finish(&self, id: &str, result: Result<()>) {
        self.update(id, |job| {
            job.running = false;
            job.waiting_for = None;
            let stopped = result
                .as_ref()
                .is_err_and(|error| error.is::<psf_guard_backup::sqlite_copy::Cancelled>());
            job.stage = if stopped {
                "stopped"
            } else if result.is_ok() {
                "complete"
            } else {
                "error"
            }
            .into();
            job.error = if stopped {
                None
            } else {
                result.err().map(|e| format!("{e:#}"))
            };
        });
    }

    /// Whether a person asked job `id` to stop.
    pub fn stopped(&self, id: &str) -> bool {
        self.jobs
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|j| j.stopping)
    }
}

pub async fn stop_route<S: TsSyncHost>(
    State(state): State<Arc<S>>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<ApiResponse<()>>, AppError> {
    state.require_database_management()?;
    state.ts_sync_jobs().update(&id, |job| job.stopping = true);
    Ok(Json(ApiResponse::success(())))
}

pub async fn status_route<S: TsSyncHost>(
    State(state): State<Arc<S>>,
) -> Result<Json<ApiResponse<Vec<Job>>>, AppError> {
    state.require_database_management()?;
    Ok(Json(ApiResponse::success(listed_jobs(&*state))))
}

/// The sync and import jobs the status route lists, by id: every running
/// job, and finished jobs whose catalog is still registered.
pub fn listed_jobs<S: TsSyncHost>(state: &S) -> Vec<Job> {
    let mut jobs: Vec<_> = state
        .ts_sync_jobs()
        .jobs
        .lock()
        .unwrap()
        .values()
        .filter(|job| {
            job.running
                || job
                    .catalog_id
                    .as_ref()
                    .is_none_or(|id| state.sync_catalog(id).is_some())
        })
        .cloned()
        .collect();
    jobs.sort_by(|a, b| a.id.cmp(&b.id));
    jobs
}

#[derive(Debug, Deserialize)]
pub struct ImportRequest {
    pub name: String,
    pub db_path: String,
    #[serde(default)]
    pub image_dirs: Vec<String>,
    #[serde(default)]
    pub slug: Option<String>,
    /// False imports a standalone catalog copy, retaining all embedded PSF data.
    #[serde(default = "connected_by_default")]
    pub connect_source: bool,
    /// Advanced: a new catalog file in an existing directory on this server.
    #[serde(default)]
    pub destination_path: Option<String>,
}

fn connected_by_default() -> bool {
    true
}

pub async fn import_route<S: TsSyncHost>(
    State(state): State<Arc<S>>,
    Json(request): Json<ImportRequest>,
) -> Result<(StatusCode, Json<ApiResponse<Job>>), AppError> {
    state.require_database_management()?;
    require_registry_path(&*state)?;
    if request.image_dirs.is_empty() {
        return Err(AppError::BadRequest(
            "Add at least one image folder before importing Target Scheduler.".into(),
        ));
    }
    if !Path::new(&request.db_path).is_absolute() {
        return Err(AppError::BadRequest(
            "Choose an absolute Target Scheduler database path.".into(),
        ));
    }
    if let Some(slug) = &request.slug {
        psf_guard_core::slug::validate_slug(slug).map_err(AppError::BadRequest)?;
    }
    let key = format!("import:{}", uuid::Uuid::new_v4());
    let mut job = state
        .ts_sync_jobs()
        .begin(key.clone(), None, request.name.clone(), false)
        .ok_or_else(||AppError::BadRequest("A Target Scheduler import is already running. Wait for it to finish or stop it from the job list.".into()))?;
    job.source_connected = request.connect_source;
    state.ts_sync_jobs().update(&key, |stored| {
        stored.source_connected = request.connect_source
    });
    let returned = job.clone();
    queue_work(
        &state,
        IMPORT_RUNNER,
        Work::Import {
            job_id: key,
            request,
        },
    );
    Ok((StatusCode::ACCEPTED, Json(ApiResponse::success(returned))))
}

fn snapshot<S: TsSyncHost>(state: &S, job: &str, source: &Path, destination: &Path) -> Result<()> {
    psf_guard_backup::sqlite_copy::copy_online(
        source,
        destination,
        &psf_guard_backup::sqlite_copy::StepHooks {
            pause: Duration::ZERO,
            cancelled: &|| state.shutdown().is_stopping() || state.ts_sync_jobs().stopped(job),
            before_step: &|| {
                let automatic = state
                    .ts_sync_jobs()
                    .jobs
                    .lock()
                    .unwrap()
                    .get(job)
                    .is_some_and(|j| {
                        j.priority != psf_stacking::concurrency::Priority::Interactive
                    });
                if automatic {
                    state.wait_for_interactive_work_unless(
                        Duration::from_millis(250),
                        || state.ts_sync_jobs().stopped(job),
                        |waiting| {
                            state
                                .ts_sync_jobs()
                                .update(job, |j| j.waiting_for = waiting.map(str::to_owned))
                        },
                    );
                }
            },
            progress: &|done, total| {
                state.ts_sync_jobs().update(job, |j| {
                    j.pages_done = done;
                    j.pages_total = total;
                })
            },
        },
    )?;
    Ok(())
}

fn import<S: TsSyncHost>(state: &Arc<S>, job: &str, request: ImportRequest) -> Result<()> {
    let registry_path = state
        .registry_path()
        .context("The database registry is unavailable.")?;
    for directory in &request.image_dirs {
        anyhow::ensure!(
            Path::new(directory).is_dir(),
            "Image directory does not exist: {directory}"
        );
    }
    let source = dunce::canonicalize(&request.db_path)
        .context("Opening the Target Scheduler source file")?;
    let base = registry_path
        .parent()
        .context("database registry directory")?
        .join("databases");
    std::fs::create_dir_all(&base)?;
    let destination = if let Some(path) = &request.destination_path {
        let path = Path::new(path);
        anyhow::ensure!(
            path.is_absolute(),
            "Choose an absolute destination database path."
        );
        anyhow::ensure!(!path.exists(), "The destination already exists. Choose a new file; import never overwrites a database.");
        let parent = path
            .parent()
            .context("Choose a database filename inside an existing folder.")?;
        let parent =
            dunce::canonicalize(parent).context("The destination folder must already exist")?;
        parent.join(
            path.file_name()
                .context("Choose a destination database filename.")?,
        )
    } else {
        dunce::canonicalize(&base)?.join(format!("{}.sqlite", uuid::Uuid::new_v4()))
    };
    anyhow::ensure!(
        destination != source,
        "The source and destination database must be different files."
    );
    let temporary_directory = tempfile::tempdir_in(destination.parent().unwrap())?;
    let copied = temporary_directory.path().join("catalog.sqlite");
    snapshot(&**state, job, &source, &copied)?;
    state
        .ts_sync_jobs()
        .update(job, |j| j.stage = "initializing".into());
    if request.connect_source {
        let mut conn = Connection::open(&copied)?;
        let tx = conn.transaction()?;
        crate::ts_sync::initialize(&tx)?;
        tx.commit()?;
    }
    let _guard = state.registry_lock().blocking_lock();
    if state.shutdown().is_stopping() || state.ts_sync_jobs().stopped(job) {
        return Err(psf_guard_backup::sqlite_copy::Cancelled.into());
    }
    let mut registry = DbRegistry::load_or_init(&registry_path)?;
    anyhow::ensure!(
        !request.connect_source
            || !registry.databases.iter().any(|e| e
                .ts_sync
                .as_ref()
                .is_some_and(|s| Path::new(&s.source_path) == source)),
        "This Target Scheduler file is already connected to a catalog."
    );
    let name = if request.name.trim().is_empty() {
        source
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        request.name
    };
    let entry = registry
        .add(
            name,
            destination.to_string_lossy().into_owned(),
            request.image_dirs,
            request.slug,
        )?
        .clone();
    let entry = registry
        .databases
        .iter_mut()
        .find(|e| e.id == entry.id)
        .unwrap();
    entry.ts_sync = request.connect_source.then(|| Settings {
        source_path: source.to_string_lossy().into_owned(),
        ..Default::default()
    });
    let entry = entry.clone();
    // The snapshot is complete and closed before it becomes the managed file.
    tempfile::TempPath::try_from_path(copied)?
        .persist_noclobber(&destination)
        .map_err(|e| e.error)
        .context("Publishing the imported catalog without overwriting another file")?;
    let result = (|| -> Result<_> {
        let opened = state
            .open_database(&entry)
            .map_err(|error| anyhow::anyhow!(error.message()))?;
        registry.save(&registry_path)?;
        Ok(opened)
    })();
    let opened = match result {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&destination);
            return Err(e);
        }
    };
    state.use_database(opened);
    state.ts_sync_jobs().update(job, |j| {
        j.catalog_id = Some(entry.id.clone());
        j.name = entry.name.clone();
        j.source_connected = entry.ts_sync.is_some();
    });
    if let Some(context) = state.sync_catalog(&entry.id) {
        context.ensure_cache_available();
        let key = context.catalog().key();
        state.grade_synced_calibration(&key);
        state.queue_flat_measuring(
            &key,
            psf_stacking::calibration::flat_groups::job::Scope::everything(),
        );
    }
    Ok(())
}

/// Metadata is a wake-up hint, never a sync cursor. Each run merges a fresh
/// SQLite snapshot by GUID, including grade edits and old-row updates.
type Stamp = Vec<Option<(u64, std::time::SystemTime)>>;

fn stamp(path: &str) -> Stamp {
    [
        path.to_string(),
        format!("{path}-wal"),
        format!("{path}-journal"),
    ]
    .iter()
    .map(|p| {
        std::fs::metadata(p)
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)))
    })
    .collect()
}

pub(crate) fn due(
    settings: &Settings,
    previous: Option<(&Stamp, Duration)>,
    current: &Stamp,
) -> bool {
    match previous {
        None => settings.on_open,
        Some((stamp, elapsed)) => {
            elapsed >= Duration::from_secs(30)
                && ((settings.on_change && stamp != current)
                    || (settings.interval_minutes > 0
                        && elapsed
                            >= Duration::from_secs(u64::from(settings.interval_minutes) * 60)))
        }
    }
}

/// Checks every 10 seconds for catalogs whose Target Scheduler sync is due,
/// and queues their syncs.
pub fn spawn<S: TsSyncHost>(state: Arc<S>) {
    // When each database's files were last seen, and when a sync was last
    // tried, across runs.
    let observed: Arc<Mutex<HashMap<DatabaseId, (Stamp, Instant)>>> = Arc::default();
    psf_guard_core::schedule::every(
        &state,
        "Target Scheduler sync",
        psf_guard_core::schedule::Every::after(Duration::ZERO, Duration::from_secs(10)),
        move |state| {
            let observed = Arc::clone(&observed);
            async move {
                // It reads the registry and stamps files: off the runtime.
                let _ = tokio::task::spawn_blocking(move || {
                    queue_due_syncs(&state, &mut observed.lock().unwrap())
                })
                .await;
            }
        },
    );
}

/// Queue a sync for each database whose Target Scheduler connection is due.
fn queue_due_syncs<S: TsSyncHost>(
    state: &Arc<S>,
    observed: &mut HashMap<DatabaseId, (Stamp, Instant)>,
) {
    let Some(path) = state.registry_path() else {
        return;
    };
    let Ok(registry) = DbRegistry::load_or_init(&path) else {
        return;
    };
    for entry in registry.databases {
        let Some(settings) = entry.ts_sync.clone() else {
            continue;
        };
        if settings.validate(Path::new(&entry.db_path)).is_err() {
            continue;
        }
        let current = [stamp(&settings.source_path), stamp(&entry.db_path)].concat();
        let now = Instant::now();
        let run = due(
            &settings,
            observed
                .get(&entry.id)
                .map(|(stamp, attempt)| (stamp, attempt.elapsed())),
            &current,
        );
        if !observed.contains_key(&entry.id) {
            observed.insert(entry.id.clone(), (current.clone(), now));
        }
        if !run {
            continue;
        }
        if let Some(job) = state.ts_sync_jobs().begin(
            entry.id.to_string(),
            Some(entry.id.clone()),
            entry.name.clone(),
            true,
        ) {
            observed.insert(entry.id.clone(), (current, now));
            let runner = entry.id.to_string();
            queue_work(
                state,
                &runner,
                Work::Sync {
                    job_id: job.id,
                    entry: Box::new(entry),
                    settings,
                },
            );
        }
    }
}

/// Target Scheduler imports and syncs as a job: one runner per catalog for
/// its sync, and [`IMPORT_RUNNER`] for imports, which run one at a time.
pub struct TsSyncWork<S>(std::marker::PhantomData<fn() -> S>);

/// The runner of every import. No catalog id contains a colon, so it never
/// shares a runner with a sync.
const IMPORT_RUNNER: &str = "import:";

/// The work asked for, until the runner takes it.
pub struct Queue<S> {
    pending: Option<Work>,
    /// The runtime the pending work's async steps run on.
    runtime: Option<tokio::runtime::Handle>,
    /// The job the runner holds, so a failed runner records that one.
    current: Option<String>,
    /// The server that asked, so a failed runner can record how the job
    /// ended.
    server: std::sync::Weak<S>,
}

impl<S> Default for Queue<S> {
    fn default() -> Self {
        Self {
            pending: None,
            runtime: None,
            current: None,
            server: std::sync::Weak::new(),
        }
    }
}

impl<S> Queue<S> {
    /// The job the runner held and the one it had not taken yet, removed
    /// from the queue.
    fn take_lost(&mut self) -> Vec<String> {
        self.current
            .take()
            .into_iter()
            .chain(self.pending.take().map(|work| work.job_id().to_string()))
            .collect()
    }
}

/// What a job lost by a failed runner ends with.
const RUNNER_FAILED: &str = "Target Scheduler sync stopped unexpectedly.";

/// Records each lost job as failed.
fn finish_lost(jobs: &Manager, lost: Vec<String>) {
    for job_id in lost {
        jobs.finish(&job_id, Err(anyhow::anyhow!(RUNNER_FAILED)));
    }
}

/// An import or a sync to run.
pub enum Work {
    Import {
        job_id: String,
        request: ImportRequest,
    },
    Sync {
        job_id: String,
        entry: Box<DbEntry>,
        settings: Settings,
    },
}

impl Work {
    fn job_id(&self) -> &str {
        match self {
            Self::Import { job_id, .. } | Self::Sync { job_id, .. } => job_id,
        }
    }
}

/// A queued item, with the runtime its async steps run on.
pub struct Item {
    work: Work,
    runtime: tokio::runtime::Handle,
}

impl<S: TsSyncHost> CatalogWork for TsSyncWork<S> {
    type Host = S;
    type Key = String;
    type Queue = Queue<S>;
    type Status = ();
    type Item = Item;
    const RUNNER: &'static str = "ts-sync";
    /// Each import or sync holds the server's stop itself, labelled with
    /// what it is.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = None;

    fn next(_: &S, _: &String, queue: &mut Queue<S>, _: Instant) -> Step<Item> {
        queue.current = None;
        match (queue.pending.take(), queue.runtime.clone()) {
            (Some(work), Some(runtime)) => {
                queue.current = Some(work.job_id().to_string());
                Step::Run(Item { work, runtime })
            }
            _ => Step::Exit,
        }
    }

    fn run(
        state: &Arc<S>,
        _: &String,
        _: &CatalogJob<Self>,
        item: Item,
        _: &psf_stacking::concurrency::Stop,
    ) {
        let _runtime = item.runtime.enter();
        let job_id = item.work.job_id().to_string();
        let result = match item.work {
            Work::Import { job_id, request } => run_import(state, &job_id, request),
            Work::Sync {
                job_id,
                entry,
                settings,
            } => run_sync(state, &job_id, &entry, &settings, &item.runtime),
        };
        state.ts_sync_jobs().finish(&job_id, result);
    }

    fn has_work(queue: &Queue<S>) -> bool {
        queue.pending.is_some()
    }

    /// Record the job the runner held, and the one it had not taken yet,
    /// as failed.
    fn runner_failed(queue: &mut Queue<S>, _: &mut ()) {
        let lost = queue.take_lost();
        if let Some(state) = queue.server.upgrade() {
            finish_lost(state.ts_sync_jobs(), lost);
        }
    }
}

/// Queue `work` on `runner`. Call from the async runtime: the work's async
/// steps run on it.
fn queue_work<S: TsSyncHost>(state: &Arc<S>, runner: &str, work: Work) {
    let runtime = tokio::runtime::Handle::current();
    let job_id = work.job_id().to_string();
    // Each server state has its own runners, so two servers in one
    // process keep apart.
    state.ts_sync_runners().request(state, runner, |queue| {
        queue.server = Arc::downgrade(state);
        queue.pending = Some(work);
        queue.runtime = Some(runtime);
    });
    // A stopping server starts no runner: the job ends as stopped.
    if state.shutdown().is_stopping() {
        state.ts_sync_jobs().finish(
            &job_id,
            Err(psf_guard_backup::sqlite_copy::Cancelled.into()),
        );
    }
}

/// An import on its runner: a person's, so background work waits for it.
fn run_import<S: TsSyncHost>(state: &Arc<S>, job_id: &str, request: ImportRequest) -> Result<()> {
    let label = if request.connect_source {
        "Target Scheduler import"
    } else {
        "Catalog import"
    };
    let _hold = state.shutdown().hold(label);
    let _interactive = state.begin_named_interactive_job(label);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        import(state, job_id, request)
    }))
    .unwrap_or_else(|_| {
        Err(anyhow::anyhow!(
            "Target Scheduler import stopped unexpectedly."
        ))
    })
}

/// A catalog's automatic sync on its runner: it waits while a person's
/// work runs, then copies the captures and delivers pending planning.
fn run_sync<S: TsSyncHost>(
    state: &Arc<S>,
    job_id: &str,
    entry: &DbEntry,
    settings: &Settings,
    runtime: &tokio::runtime::Handle,
) -> Result<()> {
    let _hold = state.shutdown().hold(format!("TS sync ({})", entry.name));
    state.wait_for_interactive_work_unless(
        Duration::from_millis(250),
        || state.ts_sync_jobs().stopped(job_id),
        |waiting| {
            state
                .ts_sync_jobs()
                .update(job_id, |j| j.waiting_for = waiting.map(str::to_owned))
        },
    );
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let captures = synchronize(state, &entry.id, &entry.db_path, settings);
        if captures
            .as_ref()
            .is_err_and(|e| e.is::<psf_guard_backup::sqlite_copy::Cancelled>())
        {
            return captures;
        }
        // Grade conflicts and capture errors do not revoke a separate,
        // already reviewed planning delivery.
        current_settings(&**state, &entry.id, &entry.db_path, settings)?;
        let planning = runtime.block_on(state.retry_ts_planning(&entry.id));
        if state.shutdown().is_stopping() || state.ts_sync_jobs().stopped(job_id) {
            return Err(psf_guard_backup::sqlite_copy::Cancelled.into());
        }
        match (captures, planning) {
            (Ok(()), result) | (result, Ok(())) => result,
            (Err(captures), Err(planning)) => Err(anyhow::anyhow!("{captures:#}; {planning:#}")),
        }
    }))
    .unwrap_or_else(|_| Err(anyhow::anyhow!("TS sync stopped unexpectedly.")))
}

/// Validate again between independent sync phases: a stopped job or a
/// removed/replaced connection must never send pending planning afterward.
/// The connection's settings as the registry has them now: an error when
/// the job was stopped, the server is stopping, or the connection was
/// removed or now joins another file or catalog.
pub fn current_settings<S: TsSyncHost>(
    state: &S,
    database: &DatabaseId,
    catalog: &str,
    settings: &Settings,
) -> Result<Settings> {
    if state.shutdown().is_stopping() || state.ts_sync_jobs().stopped(database.as_str()) {
        return Err(psf_guard_backup::sqlite_copy::Cancelled.into());
    }
    let entry = state
        .registry_path()
        .and_then(|p| DbRegistry::load_or_init(&p).ok())
        .and_then(|r| r.find(database).cloned())
        .context("The TS sync connection was removed while the job was running.")?;
    let current = entry
        .ts_sync
        .context("The TS sync connection was removed while the job was running.")?;
    anyhow::ensure!(entry.db_path == catalog && current.source_path == settings.source_path,
        "The TS source or catalog changed while sync was running. Start sync again for the new connection.");
    Ok(current)
}

fn synchronize<S: TsSyncHost>(
    state: &Arc<S>,
    database: &DatabaseId,
    catalog: &str,
    settings: &Settings,
) -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let copied = temporary.path().join("source.sqlite");
    snapshot(
        &**state,
        database.as_str(),
        Path::new(&settings.source_path),
        &copied,
    )?;
    state
        .ts_sync_jobs()
        .update(database.as_str(), |j| j.stage = "syncing".into());
    let snapshot = Connection::open_with_flags(copied, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if state.shutdown().is_stopping() || state.ts_sync_jobs().stopped(database.as_str()) {
        return Err(psf_guard_backup::sqlite_copy::Cancelled.into());
    }
    let _sync_guard = state.transfer_apply_lock().blocking_lock();
    if state.shutdown().is_stopping() || state.ts_sync_jobs().stopped(database.as_str()) {
        return Err(psf_guard_backup::sqlite_copy::Cancelled.into());
    }
    let current = current_settings(&**state, database, catalog, settings)?;
    let writer = if current.writeback {
        Some(
            psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
                &settings.source_path,
                OpenFlags::SQLITE_OPEN_READ_WRITE,
            ),
        )
    } else {
        None
    };
    let (mut destination, write_error) = match writer {
        Some(Ok(connection)) => (Some(connection), None),
        Some(Err(error)) => (None, Some(error)),
        None => (None, None),
    };
    // A Target Scheduler snapshot rarely carries deletions. Planning is read
    // only when it does, and a failure to read it holds the deletions for a
    // later sync rather than failing the capture sync.
    let carries_deletions =
        !psf_guard_frames::commands::project_removal::source_deletions(&snapshot)?.is_empty();
    let runtime = state.runtime();
    let deletions = match (&runtime, carries_deletions) {
        (Some(runtime), true) => runtime
            .block_on(state.deletion_rules(Some(database)))
            .unwrap_or_else(|error| {
                tracing::warn!(db = %database, "TS sync could not read Planning; holding project deletions: {}", error.message());
                crate::commands::sync::SourceDeletionRules {
                    held: Some("Planning could not be read to check for collaborations; a later sync tries again".into()),
                    ..Default::default()
                }
            }),
        (None, true) => crate::commands::sync::SourceDeletionRules {
            held: Some("Planning could not be read to check for collaborations; a later sync tries again".into()),
            ..Default::default()
        },
        (_, false) => Default::default(),
    };
    // The catalog's writer is held for the sync alone: reading the deletion
    // rules above and forgetting deleted projects below reach the catalog
    // from other threads.
    let report = match state.sync_catalog(database) {
        Some(context) => crate::ts_sync::synchronize_with(
            &mut context.catalog().writer(),
            &snapshot,
            destination.as_mut(),
            &deletions,
        )?,
        None => crate::ts_sync::synchronize_with(
            &mut psf_guard_core::scheduler_connection::open_scheduler_connection(catalog)?,
            &snapshot,
            destination.as_mut(),
            &deletions,
        )?,
    };
    // Planning forgets each project the sync deleted, as after Delete
    // project in the Library. This runner thread waits for it.
    if !report.deleted_project_guids.is_empty()
        && let Some(runtime) = &runtime
    {
        runtime.block_on(state.forget_synced_deletions(database, &report.deleted_project_guids));
    }
    if let Some(context) = state.sync_catalog(database) {
        context.register_remote_image_arrivals(&report.arrivals);
        context.ensure_cache_available();
        if report.inserted > 0 || report.updated > 0 {
            state.note_synced_arrival(database);
            state.refresh_stacks_after_sync(database);
            state.queue_flat_measuring(
                &context.catalog().key(),
                psf_stacking::calibration::flat_groups::job::Scope::everything(),
            );
        }
    }
    let conflicts = report.conflicts;
    state
        .ts_sync_jobs()
        .update(database.as_str(), |j| j.report = Some(report));
    if let Some(error) = write_error {
        anyhow::bail!("Captures were imported, but the TS file could not be opened for grade writeback: {error}");
    }
    anyhow::ensure!(conflicts==0,"{conflicts} grade changes conflict with Target Scheduler. Review the differences in Settings › Sync; those grades were not written.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_runner_records_only_the_job_it_held_as_failed() {
        let jobs = Manager::default();
        let held = jobs
            .begin("db-a".into(), Some("db-a".into()), "A".into(), true)
            .unwrap();
        let other = jobs
            .begin("db-b".into(), Some("db-b".into()), "B".into(), true)
            .unwrap();
        let mut queue = Queue::<()> {
            current: Some(held.id.clone()),
            ..Queue::default()
        };
        finish_lost(&jobs, queue.take_lost());
        assert!(queue.take_lost().is_empty(), "a lost job is recorded once");
        let jobs = jobs.jobs.lock().unwrap();
        let held = &jobs[&held.id];
        assert!(!held.running);
        assert_eq!(held.stage, "error");
        assert_eq!(held.error.as_deref(), Some(RUNNER_FAILED));
        assert!(jobs[&other.id].running, "another catalog's sync goes on");
    }

    #[test]
    fn startup_change_detection_and_schedule_are_independent() {
        let unchanged = vec![None];
        let changed = vec![];
        let mut settings = Settings::default();
        assert!(due(&settings, None, &unchanged));
        settings.on_open = false;
        assert!(!due(&settings, None, &unchanged));
        assert!(!due(
            &settings,
            Some((&unchanged, Duration::from_secs(29))),
            &changed
        ));
        assert!(due(
            &settings,
            Some((&unchanged, Duration::from_secs(30))),
            &changed
        ));
        settings.on_change = false;
        assert!(!due(
            &settings,
            Some((&unchanged, Duration::from_secs(299))),
            &changed
        ));
        assert!(due(
            &settings,
            Some((&unchanged, Duration::from_secs(300))),
            &unchanged
        ));
        settings.interval_minutes = 0;
        assert!(!due(
            &settings,
            Some((&unchanged, Duration::from_secs(86400))),
            &changed
        ));
        settings.on_change = true;
        assert!(due(
            &settings,
            Some((&unchanged, Duration::from_secs(30))),
            &changed
        ));
    }
}
