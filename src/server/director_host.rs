//! The server as the planner's host: its state implements
//! [`psf_guard_director::Host`] and each database [`Catalog`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use psf_guard_api::error::AppError;

use crate::scheduler_sync::{SchedulerSyncKind, SchedulerSyncResponse};
use crate::server::database_context::DatabaseContext;
use crate::server::handlers::{execute_scheduler_sync_paths, SyncGuardMode};
use crate::server::job_line::latest::LatestRun;
use crate::server::stack_preview::automatic::RefreshReason;
use crate::server::state::{AppState, InteractiveJobGuard};
use crate::star_detection::plugin_snapshot::{PluginProfileRequest, PluginProfileResponse};
use crate::star_detection::RecordSource;
use psf_guard_director::host::{
    Catalog, FlatExchange, Host, NightPlanRun, PlanningPush, StackOutput, UploadAnswer,
};
use psf_guard_director::Service;

impl Catalog for DatabaseContext {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn database_path(&self) -> &str {
        &self.database_path
    }
    fn cache_dir_path(&self) -> &Path {
        &self.cache_dir_path
    }
    fn ts_sync(&self) -> Option<&crate::ts_sync::Settings> {
        self.ts_sync.as_ref()
    }
    fn remote_image_upload(&self) -> Option<&crate::db_registry::RemoteImageUploadConfig> {
        self.remote_image_upload.as_ref()
    }
    fn remote_image_upload_dir(&self) -> Option<&Path> {
        self.remote_image_upload_dir.as_deref()
    }
    fn astrometry_evidence(&self) -> &Arc<crate::astrometry::AstrometryEvidenceCache> {
        &self.astrometry_evidence
    }
    fn organization_mutex(&self) -> &Arc<std::sync::Mutex<()>> {
        &self.organization_mutex
    }
    fn db(&self) -> Arc<std::sync::Mutex<rusqlite::Connection>> {
        DatabaseContext::db(self)
    }
    fn get_directory_tree(&self) -> anyhow::Result<Arc<crate::directory_tree::DirectoryTree>> {
        DatabaseContext::get_directory_tree(self)
    }
    fn find_fits_file(
        &self,
        image: &crate::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<PathBuf, AppError> {
        crate::server::handlers::find_fits_file(self, image, target_name, filename)
    }
    fn contribution_outputs(&self, project: i32, target: i32) -> Vec<StackOutput> {
        crate::server::stack_preview::contribution_outputs(self, project, target)
            .into_iter()
            .map(|(output, path)| StackOutput {
                group: serde_json::to_value(&output.group).unwrap_or_default(),
                imported_from: output
                    .wbpp
                    .as_ref()
                    .map(|source| serde_json::to_value(source).unwrap_or_default()),
                job_id: output.job_id,
                artifact_revision: output.artifact_revision,
                group_index: output.group.index,
                target_name: output.group.target_name,
                filter_name: output.group.filter_name,
                imported: output.wbpp.is_some(),
                frames: output.group.frames,
                path,
            })
            .collect()
    }
    fn sky_stacks(&self) -> std::collections::HashMap<i32, Vec<crate::sky_preview::SkyPreview>> {
        crate::server::sky_coverage::stacks_for(self)
    }
    fn after_project_removal(
        &self,
        connection: &rusqlite::Connection,
        project_id: i64,
        frames: &[crate::commands::project_removal::RemovedFrame],
    ) {
        crate::server::project_removal::after_removal(self, connection, project_id, frames)
    }
}

impl Host for AppState {
    type InteractiveGuard = InteractiveJobGuard;
    type NightPlanRun = LatestRun<String>;

    fn director(&self) -> Option<&Arc<Service>> {
        self.director.as_ref()
    }
    fn get_database(&self, slug: &str) -> Option<Arc<dyn Catalog>> {
        AppState::get_database(self, slug).map(|catalog| catalog as Arc<dyn Catalog>)
    }
    fn all_databases(&self) -> Vec<Arc<dyn Catalog>> {
        self.databases
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|catalog| catalog.clone() as Arc<dyn Catalog>)
            .collect()
    }
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext> {
        &self.astrometry
    }
    fn shutdown(&self) -> &Arc<crate::shutdown::Shutdown> {
        &self.shutdown
    }
    fn storage_roots(&self) -> &crate::config::StorageRoots {
        &self.storage_roots
    }
    fn database_management_allowed(&self) -> bool {
        self.access.database_management_allowed()
    }
    fn anonymous_trusted(&self) -> bool {
        self.access.anonymous_trusted()
    }
    fn has_sign_in(&self) -> bool {
        self.access.server_auth().is_some()
    }
    fn setup_owner(&self, headers: &axum::http::HeaderMap) -> Option<String> {
        crate::server::auth::setup_owner(self, headers)
    }
    fn registry_path(&self) -> Option<PathBuf> {
        self.registry
            .path
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
    fn registered_peers(&self) -> Vec<crate::db_registry::PeerEntry> {
        crate::server::peers::registered_peers(self)
    }
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.transfers.apply_lock
    }
    fn remote_audit(&self) -> &crate::remote_audit::RemoteAuditLog {
        &self.remote.audit
    }
    fn sync_contacts_for(
        &self,
        catalog_id: &str,
    ) -> std::collections::BTreeMap<String, crate::sync_plugin::SyncContact> {
        self.remote.sync_contacts.for_catalog(catalog_id)
    }
    fn sync_live(&self, slug: &str, now_ms: u64) -> Option<crate::sync_sequence::SyncLive> {
        let catalog = AppState::get_database(self, slug)?;
        crate::server::sync_sequence::sync_live(self, &catalog, now_ms)
    }
    fn ts_sync_stopped(&self, slug: &str) -> bool {
        self.jobs.ts_sync.stopped(slug)
    }
    fn forecast_client(&self) -> crate::forecast::ForecastClient {
        AppState::forecast_client(self)
    }
    fn worker_policy(&self) -> crate::concurrency::WorkerPolicy {
        AppState::worker_policy(self)
    }
    fn lease_workers(
        &self,
        priority: crate::concurrency::Priority,
        wanted: usize,
    ) -> crate::concurrency::WorkerLease {
        AppState::lease_workers(self, priority, wanted)
    }
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        AppState::begin_named_interactive_job(self, name)
    }
    fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        note: impl FnMut(Option<&str>),
    ) -> bool {
        AppState::wait_for_interactive_work_unless(self, nap, stop, note)
    }
    async fn flat_history_exchange(
        &self,
        slug: &str,
        snapshot: crate::flat_history::SnapshotRequest,
        results: Vec<crate::flat_history::AcknowledgeResult>,
    ) -> Result<FlatExchange, AppError> {
        let catalog = AppState::get_database(self, slug).ok_or(AppError::NotFound)?;
        crate::server::flat_history::director_exchange(catalog, snapshot, results).await
    }
    async fn receive_director_image(
        self: &Arc<Self>,
        slug: &str,
        headers: axum::http::HeaderMap,
        multipart: axum::extract::Multipart,
    ) -> Result<UploadAnswer, AppError> {
        let catalog = AppState::get_database(self, slug).ok_or(AppError::NotFound)?;
        crate::server::remote_upload::receive_director_image(
            self.clone(),
            catalog,
            headers,
            multipart,
        )
        .await
    }
    fn refresh_stacks_after_sync(&self, slug: &str) {
        self.jobs
            .auto_stacks
            .touch_database(slug, RefreshReason::Sync)
    }
    fn start_night_plan(&self, key: String, label: String, person: bool) -> Self::NightPlanRun {
        let previews = &self.jobs.previews.night_plans;
        if person {
            let guard = AppState::begin_named_interactive_job(self, label.clone());
            previews.start_as(guard, key, label)
        } else {
            previews.start_unattended(key, label)
        }
    }
    async fn send_alert(
        &self,
        settings: &crate::alert_settings::AlertSettings,
        alert: &crate::alert_message::Alert,
    ) -> Vec<crate::alert_message::Delivery> {
        crate::server::alerts::send_to_all(settings, alert).await
    }
    async fn push_planning(
        &self,
        local_path: PathBuf,
        local_id: String,
        peer: &crate::db_registry::PeerEntry,
    ) -> anyhow::Result<PlanningPush> {
        use crate::server::sync_client::{sync_remote, RemoteDirection, RemoteSyncOptions};
        let outcome = sync_remote(RemoteSyncOptions {
            direction: RemoteDirection::PushPlanning,
            local_path,
            local_id,
            peer_url: peer.base_url.clone(),
            peer_token: peer.token.clone(),
            peer_catalog: peer.catalog_id.clone(),
            reviewed_only: true,
            dry_run: false,
            with_image_data: false,
            stop: crate::concurrency::Stop::new(),
            deletions: Default::default(),
        })
        .await?;
        Ok(PlanningPush {
            applied: outcome.applied,
            summary: outcome.summary,
        })
    }
    async fn store_plugin_snapshot(
        self: &Arc<Self>,
        catalog_id: String,
        request: PluginProfileRequest,
    ) -> Result<PluginProfileResponse, AppError> {
        crate::server::star_detection_settings::store_plugin_snapshot(
            self,
            RecordSource::DirectorPlugin,
            catalog_id,
            request,
        )
        .await
    }
    fn stage_ts_planning(
        &self,
        slug: &str,
        copy: &rusqlite::Connection,
        fingerprint: String,
        result: SchedulerSyncResponse,
    ) -> anyhow::Result<String> {
        let previews = &self.transfers.previews;
        let snapshot = previews.create_empty_source_snapshot()?;
        let store = || -> anyhow::Result<String> {
            let path = previews.source_snapshot_path_for_file(&snapshot)?;
            copy.backup("main", &path, None::<fn(rusqlite::backup::Progress)>)?;
            let record = previews.store_activation(
                slug.into(),
                crate::scheduler_sync::ts_planning_request(slug),
                snapshot.clone(),
                fingerprint,
                result,
            )?;
            Ok(record.id)
        };
        store().inspect_err(|_| previews.remove_source_snapshot(&snapshot))
    }
    fn discard_ts_planning(&self, slug: &str, transfer: &str) {
        let _ = self.transfers.previews.discard(transfer, slug);
    }
    async fn send_ts_planning(
        self: &Arc<Self>,
        slug: &str,
        peer_id: &str,
        transfer: &str,
        destination: PathBuf,
    ) -> Result<SchedulerSyncResponse, String> {
        let previews = &self.transfers.previews;
        let record = previews
            .get(transfer)
            .map_err(|e| e.to_string())?
            .filter(|r| {
                r.activation
                    && r.local_db_id == slug
                    && r.request.peer_db_id == peer_id
                    && matches!(r.request.kind, SchedulerSyncKind::PushPlanning)
            })
            .ok_or(
                "The approved TS transfer expired or was removed. Preview and activate again.",
            )?;
        let source = previews
            .source_snapshot_path(&record)
            .map_err(|e| e.to_string())?;
        let run = |dry_run, guard| {
            let mut request = record.request.clone();
            request.dry_run = dry_run;
            execute_scheduler_sync_paths(
                self,
                source.clone(),
                destination.clone(),
                slug.to_string(),
                peer_id.to_string(),
                request,
                guard,
            )
        };
        // Recover a TS commit whose receipt was interrupted. A no-op comparison
        // acknowledges matching rows without overwriting anything TS changed.
        let (comparison, _) = run(
            true,
            SyncGuardMode::PlanningPreview {
                stop: crate::concurrency::Stop::new(),
            },
        )
        .await
        .map_err(sync_error)?;
        // Merged repeated templates count as a change: only the apply makes them.
        if comparison.total_inserted == 0
            && comparison.total_updated == 0
            && comparison.exposuretemplate.deleted == 0
        {
            return Ok(comparison);
        }
        run(
            false,
            SyncGuardMode::PlanningApply {
                destination_fingerprint: record.destination_fingerprint,
            },
        )
        .await
        .map(|(result, _)| result)
        .map_err(|e| {
            format!(
                "{} Preview and activate again to review the current TS planning.",
                sync_error(e)
            )
        })
    }
}

impl NightPlanRun for LatestRun<String> {
    fn stop(&self) -> &crate::concurrency::Stop {
        LatestRun::stop(self)
    }
    fn is_latest(&self) -> bool {
        LatestRun::is_latest(self)
    }
}

fn sync_error(error: psf_guard_api::error::AppError) -> String {
    use psf_guard_api::error::AppError;
    match error {
        AppError::DatabaseError(message)
        | AppError::BadRequest(message)
        | AppError::Conflict(message)
        | AppError::Forbidden(message)
        | AppError::InternalError(message)
        | AppError::NotFoundMessage(message) => message,
        _ => "The TS planning transfer could not be completed.".into(),
    }
}
