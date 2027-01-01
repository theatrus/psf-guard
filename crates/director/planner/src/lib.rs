//! Opt-in coordinator management and scoped rig reporting, not acquisition authority.
//! The outer API middleware owns browser authentication and write-role checks.

use crate::host::Catalog;
use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header::RETRY_AFTER, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use psf_guard_api::response::ApiResponse;
use psf_guard_director_meta::{
    CatalogIdentity, Error as StoreError, IdentityPage, MetaStore, NamedIdentity, Uuid,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::{
    path::Path as FilePath,
    sync::{Arc, Mutex},
};
use tokio::sync::Semaphore;
pub mod activation;
pub mod host;
pub use host::Host;
pub mod allocation;
pub mod calibration;
pub mod catalog_adoption;
pub mod catalog_discovery;
pub mod catalog_identity;
pub mod catalog_rig;
pub mod checkin;
pub mod collaboration_activation;
pub mod collaboration_auth;
pub mod comet_track;
pub mod dark_hours;
pub mod equipment_report;
pub mod feasibility;
pub mod file_delivery;
pub mod forecast;

pub async fn retry_ts_planning<S: Host>(state: &Arc<S>, slug: &DatabaseId) -> anyhow::Result<()> {
    file_delivery::retry_pending(state, slug).await
}

/// The collaboration transfer jobs, as `GET /director/v1/transfers` lists
/// them. Empty when the Director service is not running or cannot answer.
pub async fn transfer_jobs<S: Host>(state: &Arc<S>) -> Vec<serde_json::Value> {
    collaboration_auth::transfers::jobs(state)
        .await
        .unwrap_or_default()
}
pub mod framing;
pub mod image_uploads;
pub mod import_drafts;
pub mod least_recent;
pub mod live_rigs;
#[cfg(any(test, feature = "test-support"))]
pub use activation::create_director_tables as create_rig_tables_for_tests;
pub mod measured;
pub mod moonlight;
pub mod mosaic;
pub mod night_availability;
pub mod night_overrides;
pub mod night_plans;
pub mod night_review;
#[cfg(any(test, feature = "test-support"))]
pub use night_plans::API_TYPES as NIGHT_PLAN_API_TYPES;
/// The collaboration types for the browser, module by module.
#[cfg(any(test, feature = "test-support"))]
pub const COLLABORATION_API_TYPES: &[&[psf_guard_api::declarations::Declaration]] = &[
    collaboration_auth::API_TYPES,
    collaboration_auth::WORK_API_TYPES,
    collaboration_auth::REPORT_API_TYPES,
    collaboration_auth::TRANSFER_API_TYPES,
    collaboration_auth::BACKGROUND_API_TYPES,
    collaboration_activation::API_TYPES,
    collaboration_leave::API_TYPES,
];
/// The planner's types for the browser, module by module.
#[cfg(any(test, feature = "test-support"))]
pub const PLANNER_API_TYPES: &[&[psf_guard_api::declarations::Declaration]] = &[
    API_TYPES,
    activation::API_TYPES,
    catalog_adoption::API_TYPES,
    catalog_discovery::API_TYPES,
    catalog_rig::API_TYPES,
    checkin::API_TYPES,
    dark_hours::API_TYPES,
    feasibility::API_TYPES,
    framing::API_TYPES,
    moonlight::API_TYPES,
    mosaic::API_TYPES,
    plan::API_TYPES,
    plan_progress::API_TYPES,
    plan_removal::API_TYPES,
    plans::API_TYPES,
    preferences::API_TYPES,
    rig_profile::API_TYPES,
    rig_reach::API_TYPES,
    rig_removal::API_TYPES,
    rig_scheduling::API_TYPES,
    site_forecast::API_TYPES,
    site_profile::API_TYPES,
    sky_image::API_TYPES,
    sky_objects::API_TYPES,
    sky_search::API_TYPES,
    take_values::API_TYPES,
    templates::API_TYPES,
    ts_levers::API_TYPES,
    visible_sky::API_TYPES,
    file_delivery::API_TYPES,
    plugin_view::API_TYPES,
];
pub mod night_sky;
pub mod pairing;
pub mod plan;
pub mod plan_progress;
pub mod plans;
pub mod plugin_view;
pub mod program;
pub mod remote_push;
pub mod rig_availability;
pub mod ts_levers;
use psf_stacking::ids::DatabaseId;
pub use remote_push::{peer_reached, resends_under_way};
pub mod rig_profile;
pub mod rig_reach;
pub mod rig_removal;
pub mod rig_scheduling;
pub mod rows_digest;
pub mod site_forecast;
pub mod site_profile;
pub mod sky_image;
pub mod sky_objects;
pub mod sky_search;
pub mod star_detection;
pub mod take_values;
pub mod templates;
pub mod ts_snapshot;
pub mod visible_sky;
pub mod weather;
pub mod workload;

/// The default store sits beside the registry, like `auth.json`, so a test
/// registry gets its own meta store and nothing lands in the real config dir.
pub fn default_meta_path(registry: &FilePath) -> std::path::PathBuf {
    psf_guard_core::server_files::director_meta_path(registry)
}

/// An explicit path always wins. Without one, a server that may manage its
/// databases opens the default store; a read-only server leaves Director off,
/// because planning writes into rig databases at activation.
/// The meta store sits beside the registry unless a path is given. Planning
/// runs on every server; only writes into rig databases need management.
pub fn resolve_meta_path(
    explicit: Option<&FilePath>,
    registry: Option<&FilePath>,
) -> Option<std::path::PathBuf> {
    match explicit {
        Some(path) => Some(path.to_path_buf()),
        None => registry.map(default_meta_path),
    }
}

pub fn validate_registry_separation(
    meta: Option<&FilePath>,
    registry: Option<&FilePath>,
) -> anyhow::Result<()> {
    let (Some(meta), Some(registry)) = (meta, registry) else {
        return Ok(());
    };
    fn location(path: &FilePath) -> anyhow::Result<Option<std::path::PathBuf>> {
        if path.try_exists()? {
            return Ok(Some(dunce::canonicalize(path)?));
        }
        let absolute = std::path::absolute(path)?;
        let parent = absolute
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Invalid metadata path"))?;
        let parent = match dunce::canonicalize(parent) {
            Ok(parent) => parent,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        Ok(absolute.file_name().map(|name| parent.join(name)))
    }
    let meta = location(meta)?;
    let protected = [
        registry.to_path_buf(),
        psf_guard_core::auth_registry::AuthRegistry::path_for_database_registry(registry),
        psf_guard_studio_pictures::processing_setups::ProcessingSetupsRegistry::path_for_database_registry(
            registry,
        ),
        collaboration_auth::credential_path(registry),
        collaboration_auth::credential_path(registry).with_extension("lock"),
    ];
    for path in protected {
        if let (Some(meta), Some(other)) = (&meta, location(&path)?) {
            #[cfg(windows)]
            let same = meta
                .to_string_lossy()
                .eq_ignore_ascii_case(&other.to_string_lossy());
            #[cfg(not(windows))]
            let same = meta == &other;
            anyhow::ensure!(
                !same,
                "Director metadata must be separate from server registry files"
            );
        }
    }
    Ok(())
}

/// How many reads of the meta store run at once. SQLite in WAL mode serves
/// any number of readers beside one writer; this only bounds the blocking
/// threads a burst of requests can take.
fn reader_slots() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 8)
}

/// The meta store and the two gates on it. Reads share a pool of read-only
/// connections and never queue behind a write; writes take the one writer in
/// turn. `discovery_admission` is the separate gate on work that scans or
/// writes rig databases, since that takes seconds and must not stall the
/// store.
pub struct Service {
    pub path: std::path::PathBuf,
    pub writer: Mutex<MetaStore>,
    readers: Mutex<Vec<MetaStore>>,
    read_slots: Arc<Semaphore>,
    pub instance_id: Uuid,
    pub admission: Arc<Semaphore>,
    pub discovery_admission: Arc<Semaphore>,
    /// What earlier plan listings read, for the next one.
    pub plans_memo: Mutex<plans::Memo>,
    pub collaboration: collaboration_auth::SessionState,
    /// Peers a background resend is sending to now.
    pub resending: Mutex<std::collections::BTreeSet<String>>,
    /// Held while a site's forecast is asked for, so asks go one at a time.
    forecast_turn: tokio::sync::Mutex<()>,
    /// The night plans kept, and those being computed.
    pub night_plans: night_plans::Cache,
    /// When the plan for tonight is next due at any rig.
    tonights_plan: night_plans::tonights_plan::Due,
    /// The skies of each night at each site, kept across requests.
    pub skies: night_sky::Skies,
    /// What the visible sky keeps across requests: night grids, and the
    /// skies of the nights a year is sampled on.
    pub visible_sky: visible_sky::Kept,
    /// How each rig's filters respond to moonlight, until its frames change.
    pub moonlight: moonlight::Kept,
    /// The writer's [`MetaStore::planning_rows_written`] after its last
    /// write: night plans kept from an older count may be out of date.
    planning_rows: std::sync::atomic::AtomicU64,
    /// The last known state of every rig, for Live's polls.
    live_rigs: live_rigs::LiveRigs,
    /// Every rig's newest status and contacts, which the writer keeps
    /// current as it writes them.
    liveness: Arc<psf_guard_director_meta::liveness::Liveness>,
    /// What the Live table read from the store for each rig.
    live_table: checkin::LiveTable,
    /// When rig scheduling last changed each rig's projects.
    scheduling_applied: rig_reach::SchedulingApplied,
}

/// Ask for each site's cloud forecast when it is due.
pub fn spawn_site_forecasts<S: Host>(state: &Arc<S>) {
    site_forecast::spawn(state);
}

/// Keep the night plans someone read lately current.
pub fn spawn_night_plan_refresh<S: Host>(state: &Arc<S>) {
    psf_guard_core::schedule::every_until(
        state,
        state.shutdown(),
        "night plan refresh",
        psf_guard_core::schedule::Every::period(night_plans::REFRESH_EVERY),
        night_plans::refresh_kept::<S>,
    );
}

/// Send each rig's plan for tonight before dusk at its site, while that
/// alert is on.
pub fn spawn_tonights_plan_alerts<S: Host>(state: &Arc<S>) {
    psf_guard_core::schedule::every_until(
        state,
        state.shutdown(),
        "tonight's plan alerts",
        psf_guard_core::schedule::Every::period(night_plans::tonights_plan::LOOK_EVERY),
        night_plans::tonights_plan::look::<S>,
    );
}

pub fn spawn_collaboration<S: Host>(state: Arc<S>) {
    collaboration_auth::transfers::spawn(state.clone());
    collaboration_auth::background::spawn(state);
}

#[cfg(any(test, feature = "test-support"))]
impl Service {
    /// Have the next look for tonight's plans read the rigs' dusks again.
    pub fn tonights_plan_due_for_test(&self) {
        self.tonights_plan.clear_for_test();
    }
}

impl Service {
    /// The store at startup, or Planning off when it will not open: a store
    /// on a filesystem without WAL, one a newer build wrote, or a folder
    /// that cannot be written must not stop the server. The log names the
    /// path and the reason.
    pub fn configured_or_off(path: Option<&FilePath>) -> Option<Arc<Self>> {
        match Self::configured(path) {
            Ok(service) => service,
            Err(error) => {
                tracing::error!(
                    "Planning is off: its store at {} would not open: {error:#}",
                    path.map(|path| path.display().to_string())
                        .unwrap_or_default()
                );
                None
            }
        }
    }

    /// Call during startup, never with a client-supplied filesystem path.
    pub fn configured(path: Option<&FilePath>) -> anyhow::Result<Option<Arc<Self>>> {
        let Some(path) = path else { return Ok(None) };
        let store = if path.try_exists()? {
            MetaStore::open(path)?
        } else {
            MetaStore::create(path)?
        };
        let planning_rows = std::sync::atomic::AtomicU64::new(store.planning_rows_written());
        let mut store = store;
        let liveness = store.keep_liveness()?;
        Ok(Some(Arc::new(Self {
            path: path.to_path_buf(),
            instance_id: store.instance_id(),
            planning_rows,
            writer: Mutex::new(store),
            readers: Mutex::new(Vec::new()),
            read_slots: Arc::new(Semaphore::new(reader_slots())),
            admission: Arc::new(Semaphore::new(1)),
            discovery_admission: Arc::new(Semaphore::new(1)),
            plans_memo: Mutex::new(plans::Memo::default()),
            collaboration: collaboration_auth::SessionState::default(),
            resending: Mutex::new(std::collections::BTreeSet::new()),
            forecast_turn: tokio::sync::Mutex::new(()),
            night_plans: night_plans::Cache::default(),
            tonights_plan: Default::default(),
            skies: night_sky::Skies::default(),
            visible_sky: visible_sky::Kept::default(),
            moonlight: moonlight::Kept::default(),
            live_rigs: live_rigs::LiveRigs::default(),
            liveness,
            live_table: checkin::LiveTable::default(),
            scheduling_applied: rig_reach::SchedulingApplied::beside(path),
        })))
    }

    /// A write, in turn behind every other write. Dropping the HTTP request
    /// must not release the permit while its SQLite write still runs, so the
    /// permit travels into the blocking task.
    pub async fn run<T: Send + 'static>(
        self: Arc<Self>,
        operation: impl FnOnce(&mut MetaStore) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, Error> {
        self.with_writer(move |store| operation(store).map_err(Error::from))
            .await
    }

    /// Frames a collaboration capture or report names, which removing
    /// rejects must leave in place.
    pub async fn reported_image_guids(
        self: Arc<Self>,
    ) -> Result<std::collections::BTreeSet<String>, String> {
        self.query(|store| store.reported_image_guids())
            .await
            .map_err(|error| format!("{error:?}"))
    }

    /// GUIDs of every project a plan links, in any catalog, lower case.
    pub async fn linked_source_project_guids(
        self: Arc<Self>,
    ) -> Result<std::collections::BTreeSet<String>, String> {
        self.query(|store| store.linked_source_project_guids())
            .await
            .map_err(|error| format!("{error:?}"))
    }

    /// The plan that links a catalog's project, for a deletion preview.
    /// `None` too when another registered file with the same catalog
    /// identity stands for the catalog in Planning.
    pub async fn source_project_plan(
        self: Arc<Self>,
        catalogs: Vec<Arc<dyn Catalog>>,
        slug: String,
        source_project_guid: Uuid,
    ) -> Result<Option<psf_guard_director_meta::merge::SourcePlan>, String> {
        let instance = self.instance_id;
        self.query(move |store| {
            let Some(catalog) = planning_identity(instance, &catalogs, &slug) else {
                return Ok(None);
            };
            store.source_project_plan(catalog, source_project_guid)
        })
        .await
        .map_err(|error| format!("{error:?}"))
    }

    /// GUIDs of a catalog's projects whose plan came from a collaboration,
    /// lower case. Empty when another registered file stands for the
    /// catalog in Planning.
    pub async fn collaboration_source_projects(
        self: Arc<Self>,
        catalogs: Vec<Arc<dyn Catalog>>,
        slug: String,
    ) -> Result<std::collections::BTreeSet<String>, String> {
        let instance = self.instance_id;
        self.query(move |store| {
            let Some(catalog) = planning_identity(instance, &catalogs, &slug) else {
                return Ok(Default::default());
            };
            store.collaboration_source_projects(catalog)
        })
        .await
        .map_err(|error| format!("{error:?}"))
    }

    /// Forget a catalog's project that was deleted there: its link to a plan
    /// and the plan's work for that rig. Returns the plan, if one linked it.
    /// A copy of a catalog that another file stands for changes nothing.
    pub async fn forget_source_project(
        self: Arc<Self>,
        catalogs: Vec<Arc<dyn Catalog>>,
        slug: String,
        source_project_guid: Uuid,
    ) -> Result<Option<Uuid>, String> {
        let instance = self.instance_id;
        self.run(move |store| {
            let Some(catalog) = planning_identity(instance, &catalogs, &slug) else {
                return Ok(None);
            };
            store.forget_source_project(catalog, source_project_guid)
        })
        .await
        .map_err(|error| format!("{error:?}"))
    }

    /// A read on a pooled read-only connection: it runs beside any write
    /// and beside other reads, and sees the last committed state.
    pub async fn query<T: Send + 'static>(
        self: Arc<Self>,
        operation: impl FnOnce(&MetaStore) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, Error> {
        self.with_reader(move |store| operation(store).map_err(Error::from))
            .await
    }

    /// Like [`Self::run`] for a handler with its own error type; the
    /// closure may do other blocking work (rig databases) around the store.
    pub async fn with_writer<T, E>(
        self: Arc<Self>,
        operation: impl FnOnce(&mut MetaStore) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        let permit = admit(&self.admission).await?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut store = self.writer.lock().map_err(|_| Error::Internal)?;
            let result = operation(&mut store);
            self.planning_rows.store(
                store.planning_rows_written(),
                std::sync::atomic::Ordering::Release,
            );
            result
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "Director metadata worker failed");
            Error::Internal
        })?
    }

    /// Like [`Self::query`] for a handler with its own error type.
    pub async fn with_reader<T, E>(
        self: Arc<Self>,
        operation: impl FnOnce(&MetaStore) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        let slot = admit(&self.read_slots).await?;
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let reader = self.readers.lock().map_err(|_| Error::Internal)?.pop();
            let reader = match reader {
                Some(reader) => reader,
                None => MetaStore::open_reader(&self.path).map_err(Error::from)?,
            };
            // One snapshot for the whole operation, so reads that belong
            // together never straddle a write that commits between them.
            let result = match reader.snapshot() {
                Ok(snapshot) => {
                    let result = operation(&reader);
                    match snapshot.end() {
                        Err(error) if result.is_ok() => Err(Error::from(error).into()),
                        _ => result,
                    }
                }
                Err(error) => Err(Error::from(error).into()),
            };
            // A reader whose snapshot could not be ended is dropped, never
            // pooled with an old view.
            if reader.is_idle()
                && let Ok(mut idle) = self.readers.lock()
            {
                idle.push(reader);
            }
            result
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "Director metadata reader failed");
            Error::Internal
        })?
    }
}

#[derive(Clone, Debug)]
pub enum Error {
    Disabled,
    Forbidden,
    Invalid,
    Missing,
    Conflict,
    /// The coordinator, catalog and rig identities in a report do not agree.
    WrongRig,
    Busy,
    Internal,
    /// A well-formed request the stored record will not take, and why.
    Refused(String),
    /// The request needs more than this caller has, and what that is.
    Denied(&'static str),
    /// The rig's mode does not take this request, and why.
    Mode(String),
    /// A row changed since the person read it, and which.
    Changed(String),
    /// A file outside PSF Guard is busy or did not take a write, and what
    /// that left.
    Unavailable(String),
}

/// Why a Target Scheduler rig refuses overrides.
pub const NOT_DIRECTOR: &str = "Overrides are only for Director rigs. For this rig, change its projects under Target Scheduler settings.";

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::InvalidInput => Self::Invalid,
            StoreError::NotFound => Self::Missing,
            StoreError::Conflict => Self::Conflict,
            StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
                if matches!(
                    code.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) =>
            {
                Self::Busy
            }
            other => {
                tracing::error!(error = ?other, "Director metadata storage failed");
                Self::Internal
            }
        }
    }
}

impl From<psf_guard_core::catalog::StoreFailure> for Error {
    fn from(failure: psf_guard_core::catalog::StoreFailure) -> Self {
        tracing::error!(%failure, "A catalog step failed");
        Self::Internal
    }
}

/// Director errors keep no SQLite error, so none reads as corruption; a
/// replaced file is still found by its fingerprint.
impl psf_guard_core::catalog::StoreError for Error {
    fn is_corruption(&self) -> bool {
        false
    }
}

impl From<crate::catalog_identity::Error> for Error {
    fn from(error: crate::catalog_identity::Error) -> Self {
        use crate::catalog_identity::Error as IdentityError;
        match error {
            IdentityError::Sqlite(error) => StoreError::from(error).into(),
            IdentityError::Conflict => Self::Conflict,
            IdentityError::InvalidIdentity => Self::Invalid,
            other => {
                tracing::error!(error = ?other, "Director catalog identity failed");
                Self::Internal
            }
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        use psf_guard_api::response::ApiErrorCode;
        let code = match &self {
            Self::Mode(_) => Some(ApiErrorCode::RigMode),
            Self::Conflict | Self::Changed(_) => Some(ApiErrorCode::Changed),
            _ => None,
        };
        let (status, message) = match self {
            Self::Refused(reason) => (StatusCode::UNPROCESSABLE_ENTITY, reason),
            Self::Mode(reason) | Self::Changed(reason) => (StatusCode::CONFLICT, reason),
            Self::Unavailable(reason) => (StatusCode::SERVICE_UNAVAILABLE, reason),
            Self::Denied(reason) => (StatusCode::FORBIDDEN, reason.to_owned()),
            other => {
                let (status, message) = match other {
                    Self::Disabled => (StatusCode::NOT_FOUND, "Director metadata is disabled"),
                    Self::Forbidden => (
                        StatusCode::FORBIDDEN,
                        "Director metadata requires database management",
                    ),
                    Self::Invalid => (StatusCode::BAD_REQUEST, "Invalid Director metadata request"),
                    Self::Missing => (StatusCode::NOT_FOUND, "Director record not found"),
                    Self::Conflict => (
                        StatusCode::CONFLICT,
                        "This record changed since it was loaded. Reload, then try again.",
                    ),
                    Self::WrongRig => (
                        StatusCode::FORBIDDEN,
                        "Coordinator, catalog and rig identities do not match this server's binding",
                    ),
                    Self::Busy => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "Director is busy. Try again in a moment.",
                    ),
                    Self::Internal
                    | Self::Refused(_)
                    | Self::Denied(_)
                    | Self::Mode(_)
                    | Self::Changed(_)
                    | Self::Unavailable(_) => (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Director metadata operation failed; see server logs",
                    ),
                };
                (status, message.to_owned())
            }
        };
        let body = ApiResponse::<()> {
            code,
            ..ApiResponse::error(message)
        };
        let mut response = (status, Json(body)).into_response();
        if status == StatusCode::SERVICE_UNAVAILABLE {
            response
                .headers_mut()
                .insert(RETRY_AFTER, "1".parse().unwrap());
        }
        response
    }
}

/// Every registered database that carries a catalog identity, one per
/// identity. Two files with the same identity are one catalog copied by hand;
/// the first by slug stands for it and the rest are named, never merged, so a
/// copy can not receive a plan meant for the original.
pub struct IdentifiedCatalogs {
    by_id: BTreeMap<Uuid, (CatalogIdentity, Arc<dyn Catalog>)>,
    /// One line per file left out, for the operator.
    pub duplicates: Vec<String>,
}

impl IdentifiedCatalogs {
    pub fn get(&self, id: Uuid) -> Option<&Arc<dyn Catalog>> {
        self.by_id.get(&id).map(|(_, context)| context)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&CatalogIdentity, &Arc<dyn Catalog>)> {
        self.by_id
            .values()
            .map(|(identity, context)| (identity, context))
    }
}

/// The identity an unadopted file gets until one is written into it: fixed
/// by this instance and the file's path, so a read-only server sees the same
/// rig across restarts and the same id is written once management allows.
pub fn derived_identity(instance: Uuid, path: &str) -> CatalogIdentity {
    let canonical = dunce::canonicalize(path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_owned());
    CatalogIdentity {
        id: Uuid::new_v5(&instance, canonical.as_bytes()),
        origin_instance_id: instance,
    }
}

/// The identity an explicit review plans a file under, and whether it must
/// be a new catalog. A file with no identity row that the store already
/// knows under its derived identity keeps that one, so a client's id cannot
/// make it a second catalog and rig and leave the first one's profile and
/// links behind. Any other file without a row takes the client's id, new.
fn reviewed_identity(
    store: &MetaStore,
    saved: Option<CatalogIdentity>,
    instance: Uuid,
    path: &str,
    requested: Uuid,
) -> Result<(CatalogIdentity, bool), Error> {
    if let Some(saved) = saved {
        return Ok((saved, false));
    }
    let derived = derived_identity(instance, path);
    if store.catalog_identity(derived.id)?.is_some() {
        return Ok((derived, false));
    }
    Ok((
        CatalogIdentity {
            id: requested,
            origin_instance_id: instance,
        },
        true,
    ))
}

/// The identity Planning knows the catalog `slug` by, or `None` when an
/// earlier file with the same identity stands for it.
fn planning_identity(instance: Uuid, catalogs: &[Arc<dyn Catalog>], slug: &str) -> Option<Uuid> {
    let catalog = catalogs
        .iter()
        .find(|catalog| catalog.catalog().id.as_str() == slug)?;
    let identity = identity_of(instance, catalog.catalog()).id;
    identified_catalogs(catalogs, instance)
        .get(identity)
        .is_some_and(|chosen| chosen.catalog().id.as_str() == slug)
        .then_some(identity)
}

/// The identity a catalog's file carries, or the one it would be given.
pub fn identity_of(instance: Uuid, catalog: &psf_guard_core::catalog::Catalog) -> CatalogIdentity {
    read_identity(catalog)
        .unwrap_or_else(|| derived_identity(instance, catalog.database_path.as_str()))
}

/// Read each file's identity once, in slug order so the choice is stable. An
/// unadopted file counts under its derived identity, so a read-only server
/// still plans over it.
pub fn identified_catalogs(catalogs: &[Arc<dyn Catalog>], instance: Uuid) -> IdentifiedCatalogs {
    identified_catalogs_read(catalogs, instance).0
}

/// [`identified_catalogs`], and whether every file could be read. A file
/// that could not be read counts under its derived identity, which may not
/// be the one it carries, so a caller that keeps the answer should not keep
/// that one.
pub fn identified_catalogs_read(
    catalogs: &[Arc<dyn Catalog>],
    instance: Uuid,
) -> (IdentifiedCatalogs, bool) {
    let mut sorted: Vec<&Arc<dyn Catalog>> = catalogs.iter().collect();
    sorted.sort_by(|a, b| a.catalog().id.as_str().cmp(b.catalog().id.as_str()));
    let mut found = IdentifiedCatalogs {
        by_id: BTreeMap::new(),
        duplicates: Vec::new(),
    };
    let mut all_read = true;
    for context in sorted {
        let identity = match read_identity_checked(context.catalog()) {
            Ok(Some(identity)) => identity,
            Ok(None) => derived_identity(instance, context.catalog().database_path.as_str()),
            Err(()) => {
                all_read = false;
                derived_identity(instance, context.catalog().database_path.as_str())
            }
        };
        match found.by_id.get(&identity.id) {
            Some((_, first)) => {
                found.duplicates.push(copy_warning(
                    context.catalog().name.as_str(),
                    first.catalog().name.as_str(),
                ));
            }
            None => {
                found.by_id.insert(identity.id, (identity, context.clone()));
            }
        }
    }
    (found, all_read)
}

/// What the operator reads about a registered file that carries another
/// file's identity.
pub fn copy_warning(copy: &str, original: &str) -> String {
    format!(
        "{copy}: carries the same catalog identity as {original}, so it is left out of planning as a copy. Remove it from the registry, or drop its psf_guard_catalog_identity table to plan it separately."
    )
}

/// The identity a catalog's file carries, or `None` for an unadopted or
/// unreadable file. Never writes.
pub fn read_identity(catalog: &psf_guard_core::catalog::Catalog) -> Option<CatalogIdentity> {
    read_identity_checked(catalog).ok().flatten()
}

/// [`read_identity`], telling an unadopted file (`Ok(None)`) from one that
/// could not be read (`Err`).
fn read_identity_checked(
    catalog: &psf_guard_core::catalog::Catalog,
) -> Result<Option<CatalogIdentity>, ()> {
    crate::catalog_identity::read(&catalog.reader()).map_err(|_| ())
}

pub fn routes<S: Host>() -> Router<Arc<S>> {
    Router::new()
        .merge(pairing::routes())
        .merge(collaboration_auth::routes())
        .route("/status", get(status::<S>))
        .route(
            "/catalogs/{slug}/discovery",
            get(catalog_discovery::discover::<S>),
        )
        .route(
            "/projects",
            get(list_projects::<S>).post(create_project::<S>),
        )
        .route(
            "/catalogs/{slug}/mappings",
            get(catalog_adoption::mappings::<S>),
        )
        .route(
            "/catalogs/{slug}/rig/preview",
            axum::routing::post(catalog_rig::preview::<S>),
        )
        .route(
            "/catalogs/{slug}/rig/apply",
            axum::routing::post(catalog_rig::apply::<S>),
        )
        .route(
            "/catalogs/{slug}/rig/profile",
            get(rig_profile::get::<S>)
                .put(rig_profile::put::<S>)
                .layer(DefaultBodyLimit::max(
                    psf_guard_director_core::MAX_REQUEST_BYTES,
                )),
        )
        .route("/catalogs/{slug}/rig/plugin", get(plugin_view::get::<S>))
        .route(
            "/catalogs/{slug}/rig/removal",
            get(rig_removal::preview::<S>),
        )
        .route(
            "/rigs/{rig}/equipment",
            axum::routing::put(rig_profile::report_equipment::<S>).layer(DefaultBodyLimit::max(
                psf_guard_director_core::MAX_REQUEST_BYTES,
            )),
        )
        .route(
            "/rigs/{rig}/equipment-reports",
            get(equipment_report::list::<S>)
                .post(equipment_report::submit::<S>)
                .layer(DefaultBodyLimit::max(
                    psf_guard_director_core::MAX_REQUEST_BYTES,
                )),
        )
        .route(
            "/rigs/{rig}/moonlight",
            axum::routing::post(moonlight::tonight::<S>),
        )
        .route("/rigs/{rig}/uploads", get(image_uploads::state::<S>))
        .route(
            "/rigs/{rig}/images",
            axum::routing::post(image_uploads::upload::<S>).layer(DefaultBodyLimit::max(
                psf_guard_import::remote_upload_response::MAX_MULTIPART_BYTES,
            )),
        )
        .route(
            "/rigs/{rig}/star-detection-settings",
            axum::routing::post(star_detection::submit::<S>).layer(DefaultBodyLimit::max(
                psf_guard_quality::star_detection::plugin_snapshot::MAX_PLUGIN_BODY_BYTES,
            )),
        )
        .route(
            "/rigs/{rig}/equipment-reports/{client}/accept",
            axum::routing::post(equipment_report::accept::<S>),
        )
        .route(
            "/catalogs/{slug}/adoption/preview",
            axum::routing::post(catalog_adoption::preview::<S>).layer(DefaultBodyLimit::max(
                psf_guard_director_core::MAX_REQUEST_BYTES,
            )),
        )
        .route(
            "/catalogs/{slug}/adoption/apply",
            axum::routing::post(catalog_adoption::apply::<S>).layer(DefaultBodyLimit::max(
                psf_guard_director_core::MAX_REQUEST_BYTES,
            )),
        )
        .route(
            "/framing/preview",
            axum::routing::post(framing::preview::<S>).layer(DefaultBodyLimit::max(
                psf_guard_director_core::MAX_REQUEST_BYTES,
            )),
        )
        .route(
            "/projects/{id}/framing",
            get(framing::get_draft::<S>)
                .put(framing::put_draft::<S>)
                .layer(DefaultBodyLimit::max(
                    psf_guard_director_core::MAX_REQUEST_BYTES,
                )),
        )
        .route("/rigs/profiles", get(framing::rig_profiles::<S>))
        .route("/catalogs/{slug}/templates", get(plan::templates::<S>))
        .route("/rigs/{rig}/program", get(program::pull::<S>))
        .route(
            "/rigs/{rig}/allocation",
            get(allocation::get_allocation::<S>).post(allocation::admit::<S>),
        )
        .route(
            "/rigs/{rig}/allocation/start",
            axum::routing::post(allocation::start::<S>),
        )
        .route(
            "/rigs/{rig}/workload-policy",
            get(workload::get_policy::<S>).put(workload::commission::<S>),
        )
        .route(
            "/rigs/{rig}/workloads/request",
            axum::routing::post(workload::request::<S>),
        )
        .route(
            "/rigs/{rig}/workloads/release",
            axum::routing::post(workload::release::<S>),
        )
        .route(
            "/rigs/{rig}/workloads/{allocation}/close",
            axum::routing::post(workload::close::<S>),
        )
        .route(
            "/rigs/{rig}/workloads/{allocation}/reconcile",
            axum::routing::post(workload::reconcile::<S>),
        )
        .route(
            "/rigs/{rig}/checkin",
            axum::routing::post(checkin::check_in::<S>).layer(DefaultBodyLimit::max(
                psf_guard_director_core::MAX_REQUEST_BYTES * 4,
            )),
        )
        .route(
            "/rigs/{rig}/status",
            axum::routing::post(checkin::report_status::<S>).layer(DefaultBodyLimit::max(
                psf_guard_director_core::MAX_REQUEST_BYTES,
            )),
        )
        .route(
            "/rigs/{rig}/operations",
            axum::routing::post(checkin::operation_check_in::<S>).layer(DefaultBodyLimit::max(
                psf_guard_director_core::MAX_REQUEST_BYTES,
            )),
        )
        .route("/rigs/status", get(checkin::statuses::<S>))
        .route("/rigs/summary", get(checkin::summary::<S>))
        .route("/plans", get(plans::list::<S>))
        .route(
            "/projects/{id}/feasibility",
            axum::routing::post(feasibility::evaluate::<S>),
        )
        .route("/night-plans", axum::routing::post(night_plans::plan::<S>))
        .route(
            "/projects/{id}/projection",
            axum::routing::post(night_plans::projection::<S>),
        )
        .route("/projects/{id}/activation", get(activation::last::<S>))
        .route("/projects/{id}/mosaic", get(mosaic::get::<S>))
        .route(
            "/projects/{id}/activation/preview",
            axum::routing::post(activation::preview::<S>),
        )
        .route(
            "/projects/{id}/activation/check",
            get(activation::check::<S>),
        )
        .route(
            "/projects/{id}/activation/collaboration",
            get(collaboration_activation::context::<S>),
        )
        .route(
            "/projects/{id}/activation/apply",
            axum::routing::post(activation::apply::<S>),
        )
        .route(
            "/projects/{id}/activation/push",
            axum::routing::post(activation::push::<S>),
        )
        .route(
            "/projects/{id}/plan",
            get(plan::get_plan::<S>)
                .put(plan::put_plan::<S>)
                .layer(DefaultBodyLimit::max(
                    psf_guard_director_core::MAX_REQUEST_BYTES,
                )),
        )
        .route(
            "/projects/{id}/plan/take-target-scheduler",
            axum::routing::post(take_values::take::<S>),
        )
        .route(
            "/projects/{id}/plan/progress",
            get(plan_progress::progress::<S>),
        )
        .route(
            "/projects/{id}/plan/dark-hours",
            get(dark_hours::dark_hours::<S>),
        )
        .route("/sky/surveys", get(sky_image::surveys::<S>))
        .route("/sky/cutout", get(sky_image::cutout::<S>))
        .route("/sky/resolve", get(sky_image::resolve::<S>))
        .route("/sky/search", get(sky_search::search::<S>))
        .route("/sky/objects", get(sky_objects::marks::<S>))
        .route(
            "/sky/visible-region",
            axum::routing::post(visible_sky::evaluate::<S>),
        )
        .route(
            "/sky/visible-places",
            axum::routing::post(visible_sky::places::<S>),
        )
        .route(
            "/projects/{id}",
            get(project::<S>).patch(rename_project::<S>),
        )
        .route(
            "/projects/{id}/deletion",
            get(plan_removal::preview::<S>).post(plan_removal::delete::<S>),
        )
        .route(
            "/projects/{id}/collaboration/leave",
            get(collaboration_leave::preview::<S>).post(collaboration_leave::leave::<S>),
        )
        .route(
            "/projects/{id}/attach",
            axum::routing::post(attach_project::<S>),
        )
        .route(
            "/projects/{id}/detach",
            axum::routing::post(detach_project::<S>),
        )
        .merge(configuration_api::routes())
        .merge(site_profile::routes())
        .merge(site_forecast::routes())
        .merge(weather::routes())
        .merge(calibration::routes())
        .merge(night_availability::routes())
        .merge(night_overrides::routes())
        .merge(night_review::routes::<S>())
        .merge(ts_levers::routes())
        .merge(preferences::routes())
        .merge(rig_scheduling::routes())
        .merge(templates::routes())
        .layer(DefaultBodyLimit::max(4096))
}

/// How long a request waits for its turn at a gate before it answers 503.
/// Writes queue behind one another and adoption of every database can take
/// seconds, so the wait must cover a queue of them; the browser retries a
/// 503 anyway. Reads do not wait on writes at all.
pub const ADMISSION_WAIT: std::time::Duration = if cfg!(test) {
    // Tests hold the gate on purpose to see the busy answer; they should not
    // sit through the production wait for it.
    std::time::Duration::from_secs(1)
} else {
    std::time::Duration::from_secs(20)
};

async fn admit(semaphore: &Arc<Semaphore>) -> Result<tokio::sync::OwnedSemaphorePermit, Error> {
    tokio::time::timeout(ADMISSION_WAIT, semaphore.clone().acquire_owned())
        .await
        .map_err(|_| Error::Busy)?
        .map_err(|_| Error::Internal)
}

/// Blocking file work off the async workers, with no store gate held: rig
/// database reads, frame headers, the registry file.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(work).await.map_err(|error| {
        tracing::error!(%error, "Director file worker failed");
        Error::Internal
    })
}

/// Planning reads and the meta store are open to every server.
fn enabled<S: Host>(state: &S) -> Result<Arc<Service>, Error> {
    state.director().cloned().ok_or(Error::Disabled)
}

/// Writes into rig databases (activation, adoption tables, pushes) need the
/// server's database-management permission on top.
fn writable<S: Host>(state: &S) -> Result<Arc<Service>, Error> {
    let service = enabled(state)?;
    if !state.database_management_allowed() {
        return Err(Error::Forbidden);
    }
    Ok(service)
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorStatus")]
struct Status {
    protocol_version: u32,
    enabled: bool,
    instance_id: Option<Uuid>,
    /// Whether this server may write into rig databases: activate plans,
    /// adopt catalogs in place, and edit Target Scheduler rows. Without it,
    /// Planning is read-only over the catalogs.
    database_management: bool,
}

async fn status<S: Host>(State(state): State<Arc<S>>) -> Json<ApiResponse<Status>> {
    let service = enabled(&state).ok();
    Json(ApiResponse::success(Status {
        protocol_version: 1,
        enabled: service.is_some(),
        instance_id: service.map(|s| s.instance_id),
        database_management: state.database_management_allowed(),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorIdentityQuery")]
pub struct Page {
    #[ts(optional = nullable)]
    after: Option<Uuid>,
    #[serde(default = "page_size")]
    #[ts(as = "Option<usize>", optional)]
    limit: usize,
}
fn page_size() -> usize {
    64
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorCreateIdentity")]
struct CreateIdentity {
    id: Uuid,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorRenameIdentity")]
struct RenameIdentity {
    expected_revision: u64,
    name: String,
}

async fn list_projects<S: Host>(
    State(state): State<Arc<S>>,
    Query(page): Query<Page>,
) -> Result<Json<ApiResponse<IdentityPage>>, Error> {
    Ok(Json(ApiResponse::success(
        enabled(&state)?
            .query(move |store| store.projects(page.after, page.limit))
            .await?,
    )))
}

async fn create_project<S: Host>(
    State(state): State<Arc<S>>,
    Json(request): Json<CreateIdentity>,
) -> Result<Json<ApiResponse<NamedIdentity>>, Error> {
    Ok(Json(ApiResponse::success(
        enabled(&state)?
            .run(move |store| store.create_project(request.id, &request.name))
            .await?,
    )))
}

async fn project<S: Host>(
    State(state): State<Arc<S>>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<NamedIdentity>>, Error> {
    let record = enabled(&state)?
        .query(move |store| store.project(id))
        .await?
        .ok_or(Error::Missing)?;
    Ok(Json(ApiResponse::success(record)))
}

async fn rename_project<S: Host>(
    State(state): State<Arc<S>>,
    Path(id): Path<Uuid>,
    Json(request): Json<RenameIdentity>,
) -> Result<Json<ApiResponse<NamedIdentity>>, Error> {
    Ok(Json(ApiResponse::success(
        enabled(&state)?
            .run(move |store| store.rename_project(id, request.expected_revision, &request.name))
            .await?,
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorAttachRequest")]
struct AttachRequest {
    /// The plan to absorb: every database link it has moves to this plan.
    from_project_id: Uuid,
}

/// Two databases that each made their own project for one target are two
/// plans until one is attached to the other. Only the meta store moves; the
/// next activation takes the attached project's rows over where they stand.
async fn attach_project<S: Host>(
    State(state): State<Arc<S>>,
    Path(id): Path<Uuid>,
    Json(request): Json<AttachRequest>,
) -> Result<Json<ApiResponse<psf_guard_director_meta::merge::Attached>>, Error> {
    Ok(Json(ApiResponse::success(
        enabled(&state)?
            .run(move |store| store.attach_project(id, request.from_project_id))
            .await?,
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorDetachRequest")]
struct DetachRequest {
    catalog_slug: DatabaseId,
    source_project_guid: Uuid,
    /// The name for the plan the project gets back; its own name, as a rule.
    name: String,
    /// The plan's work for this database's rig goes with the project. Sent
    /// once the person has seen what that is; without it a plan that has
    /// such work answers 409 saying what would go.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    drop_rig_work: bool,
}

/// Give one database's project a plan of its own again.
async fn detach_project<S: Host>(
    State(state): State<Arc<S>>,
    Path(id): Path<Uuid>,
    Json(request): Json<DetachRequest>,
) -> Result<axum::response::Response, Error> {
    use axum::response::IntoResponse;
    let service = enabled(&state)?;
    let catalog = state
        .get_database(&request.catalog_slug)
        .ok_or(Error::Missing)?;
    let instance = service.instance_id;
    let reading = catalog.clone();
    let identity = blocking(move || identity_of(instance, reading.catalog())).await?;
    let name = request.name.trim().to_owned();
    if name.is_empty() || name.len() > 256 {
        return Err(Error::Invalid);
    }
    let drop = request.drop_rig_work;
    let outcome = service
        .run(move |store| {
            // Ask first when the plan has work for this database's rig.
            if !drop && let Some(binding) = store.catalog_rig(identity.id)? {
                let parts = store.plan_draft(id)?.map_or(0, |plan| {
                    plan.contributions
                        .iter()
                        .filter(|c| c.rig_id == binding.rig.id)
                        .count()
                });
                if parts > 0 {
                    return Ok(Err((binding.rig.name, parts)));
                }
            }
            store
                .detach_project(
                    id,
                    identity.id,
                    request.source_project_guid,
                    Uuid::new_v4(),
                    &name,
                    drop,
                )
                .map(Ok)
        })
        .await?;
    Ok(match outcome {
        Ok(plan) => Json(ApiResponse::success(plan)).into_response(),
        Err((rig, parts)) => (
            StatusCode::CONFLICT,
            Json(ApiResponse::<()>::error(format!(
                "Detaching removes {parts} exposure goal{} for {rig} from this plan.",
                if parts == 1 { "" } else { "s" }
            ))),
        )
            .into_response(),
    })
}

pub mod collaboration_leave;
pub mod configuration_api;
pub mod plan_removal;
pub mod preferences;
/// The types this module's routes send and receive, for the browser's
/// generated types (`psf_guard::server::api_types`).
#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<Status>(),
        declaration::<Page>(),
        declaration::<CreateIdentity>(),
        declaration::<RenameIdentity>(),
        declaration::<AttachRequest>(),
        declaration::<DetachRequest>(),
        declaration::<psf_guard_director_meta::activation::ActivatedPlan>(),
        declaration::<psf_guard_director_meta::activation::ActivatedRig>(),
        declaration::<psf_guard_director_meta::activation::ActivatedTarget>(),
        declaration::<psf_guard_director_meta::activation::Activation>(),
        declaration::<psf_guard_sync::remote_audit::AuditAction>(),
        declaration::<psf_guard_sync::remote_audit::AuditOutcome>(),
        declaration::<psf_guard_director_core::bandpass::Bandpass>(),
        declaration::<psf_guard_director_core::bandpass::BandpassKind>(),
        declaration::<psf_guard_director_core::program::Binning>(),
        declaration::<psf_guard_core::ephemeris::BodyKind>(),
        declaration::<psf_guard_director_meta::profile::CameraDefaults>(),
        declaration::<psf_guard_director_meta::CatalogIdentity>(),
        declaration::<psf_guard_director_meta::catalog_rig::CatalogRig>(),
        declaration::<psf_guard_director_meta::activation::CometFraming>(),
        declaration::<psf_guard_director_core::preparation::Command>(),
        declaration::<psf_guard_director_core::program::Configuration>(),
        declaration::<psf_guard_director_core::preparation::Context>(),
        declaration::<psf_guard_director_meta::plan::Contribution>(),
        declaration::<psf_guard_director_core::Decision>(),
        declaration::<
            psf_guard_director_meta::profile::Reported<psf_guard_director_meta::profile::Limits>,
        >(),
        declaration::<psf_guard_director_core::optics::Rotation>(),
        declaration::<psf_guard_director_core::preparation::Estimates>(),
        declaration::<psf_guard_director_meta::operation_inbox::Event>(),
        declaration::<psf_guard_director_meta::operation_inbox::EventKind>(),
        declaration::<psf_guard_director_core::priority::Factor>(),
        declaration::<psf_guard_director_meta::inbox::FeedCursor>(),
        declaration::<psf_guard_director_core::optics::FieldOfView>(),
        declaration::<psf_guard_director_core::program::Filter>(),
        declaration::<psf_guard_director_meta::site_forecast::ForecastSettings>(),
        declaration::<psf_guard_director_meta::site_forecast::ForecastStatus>(),
        declaration::<psf_guard_director_meta::framing::FramingDraft>(),
        declaration::<psf_guard_director_meta::plan::Goal>(),
        declaration::<psf_guard_director_core::visibility::Horizon>(),
        declaration::<psf_guard_director_core::visibility::HorizonPoint>(),
        declaration::<psf_guard_director_meta::activation::InactiveRig>(),
        declaration::<psf_guard_sync::remote_audit::LatestAction>(),
        declaration::<psf_guard_director_core::framing::layout::Layout>(),
        declaration::<psf_guard_director_meta::profile::Limits>(),
        declaration::<psf_guard_director_core::framing::measured::MeasuredGeometry>(),
        declaration::<psf_guard_director_core::framing::measured::MeasuredSource>(),
        declaration::<psf_guard_director_core::moon::MoonPolicy>(),
        declaration::<psf_guard_director_core::moon::light::MoonlightResponse>(),
        declaration::<psf_guard_director_core::night::Night>(),
        declaration::<psf_guard_director_core::night::NightCurve>(),
        declaration::<psf_guard_director_meta::plan::Objective>(),
        declaration::<psf_guard_director_core::preparation::Observation>(),
        declaration::<psf_guard_director_core::preparation::Operation>(),
        declaration::<psf_guard_director_meta::operation_inbox::OperationReceipt>(),
        declaration::<psf_guard_director_meta::site_profile::Origin>(),
        declaration::<psf_guard_director_core::preparation::Outcome>(),
        declaration::<psf_guard_director_core::priority::Overrides>(),
        declaration::<psf_guard_director_core::framing::layout::PanelPlacement>(),
        declaration::<psf_guard_director_core::framing::PanelSize>(),
        declaration::<psf_guard_core::ephemeris::Placed>(),
        declaration::<psf_guard_director_meta::plan::PlanDraft>(),
        declaration::<psf_guard_director_meta::activation::PlanIntent>(),
        declaration::<psf_guard_director_core::priority::Policy>(),
        declaration::<psf_guard_director_core::preparation::Completion>(),
        declaration::<psf_guard_director_core::priority::Layer>(),
        declaration::<psf_guard_director_core::program::Control>(),
        declaration::<psf_guard_director_meta::catalog::ProjectMapping>(),
        declaration::<psf_guard_director_core::priority::Provenance>(),
        declaration::<psf_guard_sync::sync_sequence::RecentEvents>(),
        declaration::<psf_guard_director_meta::activation::RemotePush>(),
        declaration::<psf_guard_director_meta::rig_removal::RemovalBlocker>(),
        declaration::<psf_guard_director_core::priority::ResolvedPolicy>(),
        declaration::<psf_guard_director_meta::preferences::ResolvedScheduling>(),
        declaration::<psf_guard_director_meta::preferences::ResolvedTiming>(),
        declaration::<psf_guard_director_meta::profile::RigFilter>(),
        declaration::<psf_guard_director_meta::profile::RigFilters>(),
        declaration::<psf_guard_director_meta::framing::RigFraming>(),
        declaration::<psf_guard_director_meta::profile::RigMode>(),
        declaration::<psf_guard_director_meta::profile::RigProfile>(),
        declaration::<psf_guard_director_meta::rig_removal::RigRemoval>(),
        declaration::<psf_guard_director_meta::site_profile::RigSite>(),
        declaration::<psf_guard_director_meta::inbox::RigStatus>(),
        declaration::<psf_guard_director_core::night::Sample>(),
        declaration::<psf_guard_director_meta::preferences::SchedulingOverrides>(),
        declaration::<psf_guard_director_meta::preferences::SchedulingValues>(),
        declaration::<psf_guard_director_core::priority::Scope>(),
        declaration::<psf_guard_sync::sync_sequence::SequenceActivity>(),
        declaration::<psf_guard_sync::sync_sequence::SequenceStatus>(),
        declaration::<psf_guard_director_meta::site_forecast::SiteForecast>(),
        declaration::<psf_guard_director_meta::site_profile::SiteProfile>(),
        declaration::<psf_guard_director_meta::profile::SkyQuality>(),
        declaration::<psf_guard_director_meta::profile::Source>(),
        declaration::<psf_guard_sync::sync_sequence::SyncLive>(),
        declaration::<psf_guard_director_core::night::TargetNight>(),
        declaration::<psf_guard_director_core::night::TargetSample>(),
        declaration::<psf_guard_director_meta::plan::TemplateChoice>(),
        declaration::<psf_guard_director_meta::preferences::TimingOverrides>(),
        declaration::<psf_guard_director_meta::preferences::TimingValues>(),
        declaration::<psf_guard_director_meta::activation::TsSyncDelivery>(),
        declaration::<psf_guard_director_core::optics::Optics>(),
        declaration::<psf_guard_director_core::priority::Source>(),
        declaration::<psf_guard_director_core::framing::FramingRequest>(),
        declaration::<psf_guard_director_core::framing::FramingPreview>(),
        declaration::<psf_guard_director_meta::IdentityPage>(),
        declaration::<psf_guard_director_meta::merge::Attached>(),
        declaration::<psf_guard_director_meta::equipment_report::EquipmentReport>(),
        declaration::<psf_guard_director_core::framing::Footprint>(),
        declaration::<psf_guard_director_core::framing::Overlay>(),
        declaration::<psf_guard_director_core::framing::Panel>(),
        declaration::<psf_guard_director_core::framing::View>(),
        declaration::<psf_guard_director_core::framing::Mosaic>(),
        declaration::<psf_guard_director_core::framing::layout::LayoutIssue>(),
        declaration::<psf_guard_director_core::framing::layout::LayoutIssueKind>(),
        declaration::<psf_guard_director_meta::workload::Policy>(),
    ]
};

/// Read the offline sky map folders again at the next request, as after
/// Settings installs, removes or moves a map.
pub fn forget_sky_maps<S: Host>(state: &S) {
    sky_image::service(state).forget_maps();
}
