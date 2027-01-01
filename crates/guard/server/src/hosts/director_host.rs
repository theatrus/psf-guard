//! The server as the planner's host: its state implements
//! [`psf_guard_director::Host`] and each database [`Catalog`].

use psf_stacking::ids::{ImageId, ProjectId, StackTarget, TargetId};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use psf_guard_api::error::AppError;

use crate::databases::database_context::DatabaseContext;
use crate::state::AppState;
use psf_guard_core::job_line::latest::LatestRun;
use psf_guard_director::host::{
    Catalog, FlatExchange, FrameNoise, FusedStacks, Host, PlanningPush, StackOutput, UploadAnswer,
};
use psf_guard_director::Service;
use psf_guard_quality::star_detection::plugin_snapshot::{
    PluginProfileRequest, PluginProfileResponse,
};
use psf_guard_quality::star_detection::RecordSource;
use psf_guard_stack_preview::automatic::RefreshReason;
use psf_guard_sync::scheduler_sync::{SchedulerSyncKind, SchedulerSyncResponse};
use psf_guard_sync::scheduler_sync_run::{execute_scheduler_sync_paths, SyncGuardMode};
use psf_stacking::ids::DatabaseId;

impl Catalog for DatabaseContext {
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog {
        &self.catalog
    }
    fn ts_sync(&self) -> Option<&psf_guard_core::ts_sync_settings::Settings> {
        self.settings.ts_sync.as_ref()
    }
    fn remote_image_upload(&self) -> Option<&psf_guard_core::db_registry::RemoteImageUploadConfig> {
        self.settings.remote_image_upload.as_ref()
    }
    fn remote_image_upload_dir(&self) -> Option<&Path> {
        self.settings.remote_image_upload_dir.as_deref()
    }
    fn astrometry_evidence(&self) -> &Arc<psf_guard_quality::astrometry::AstrometryEvidenceCache> {
        &self.astrometry_evidence
    }
    fn frame_noise(&self) -> std::collections::HashMap<ImageId, FrameNoise> {
        psf_guard_quality::spatial_scan::ensure_loaded(
            &self.spatial_metrics,
            &self.catalog.cache_dir_path,
        );
        psf_guard_quality::spatial_scan::sky_noise(&self.spatial_metrics)
            .into_iter()
            .map(|noise| {
                (
                    noise.image_id,
                    FrameNoise {
                        filename: noise.filename,
                        sky_noise_adu: noise.sky_noise_adu,
                        computed_at: noise.computed_at,
                    },
                )
            })
            .collect()
    }
    fn organization_mutex(&self) -> &Arc<std::sync::Mutex<()>> {
        &self.organization_mutex
    }
    fn get_directory_tree(
        &self,
    ) -> anyhow::Result<Arc<psf_stacking::directory_tree::DirectoryTree>> {
        psf_guard_catalog::refresh::directory_tree(self)
    }
    fn find_fits_file(
        &self,
        image: &psf_stacking::models::AcquiredImage,
        target_name: &str,
        filename: &str,
    ) -> Result<PathBuf, AppError> {
        psf_guard_catalog::frame_files::find_fits_file(self, image, target_name, filename)
    }
    fn contribution_outputs(&self, project: ProjectId, target: TargetId) -> Vec<StackOutput> {
        psf_guard_stack_preview::contribution_outputs(self, project, StackTarget::from(target))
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
    fn sky_stacks(
        &self,
    ) -> std::collections::HashMap<StackTarget, Vec<psf_guard_core::sky_preview::SkyPreview>> {
        psf_guard_stack_preview::sky::stacks_for(self)
    }
    fn after_project_removal(
        &self,
        project_id: ProjectId,
        frames: &[psf_guard_frames::commands::project_removal::RemovedFrame],
    ) {
        psf_guard_catalog::project_removal::after_removal(self, project_id, frames)
    }
}

impl Host for AppState {
    type NightPlanRun = LatestRun<String>;

    fn director(&self) -> Option<&Arc<Service>> {
        self.director.as_ref()
    }
    fn get_database(&self, slug: &DatabaseId) -> Option<Arc<dyn Catalog>> {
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
    fn fused_stacks(&self, projects: &[(DatabaseId, uuid::Uuid)]) -> Vec<FusedStacks> {
        let members: Vec<_> = projects
            .iter()
            .map(|(catalog, project)| (catalog.clone(), project.to_string()))
            .collect();
        match psf_guard_fusion::sky::on_sky(self, &members) {
            Ok(found) => found
                .into_iter()
                .map(|fused| FusedStacks {
                    fused_project: fused.project.0,
                    name: fused.name,
                    stacks: fused.stacks,
                })
                .collect(),
            Err(error) => {
                tracing::warn!("The fused stacks could not be listed: {error}");
                Vec::new()
            }
        }
    }
    fn storage_roots(&self) -> &psf_guard_core::config::StorageRoots {
        &self.storage_roots
    }
    fn anonymous_trusted(&self) -> bool {
        self.access.anonymous_trusted()
    }
    fn has_sign_in(&self) -> bool {
        self.access.server_auth().is_some()
    }
    fn setup_owner(&self, headers: &axum::http::HeaderMap) -> Option<String> {
        psf_guard_auth::setup_owner(&self.access, headers)
    }
    fn registered_peers(&self) -> Vec<psf_guard_core::db_registry::PeerEntry> {
        psf_guard_sync::peers::registered_peers(self)
    }
    fn transfer_apply_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.transfers.apply_lock
    }
    fn remote_audit(&self) -> &psf_guard_sync::remote_audit::RemoteAuditLog {
        &self.remote.audit
    }
    fn sync_contacts_for(
        &self,
        catalog_id: &DatabaseId,
    ) -> std::collections::BTreeMap<String, psf_guard_sync::sync_plugin::SyncContact> {
        self.remote.sync_contacts.for_catalog(catalog_id)
    }
    fn sync_live(
        &self,
        slug: &DatabaseId,
        now_ms: u64,
    ) -> Option<psf_guard_sync::sync_sequence::SyncLive> {
        let catalog = AppState::get_database(self, slug)?;
        psf_guard_sync::sync_sequence::sync_live(self, &catalog, now_ms)
    }
    fn ts_sync_stopped(&self, slug: &DatabaseId) -> bool {
        self.jobs.ts_sync.stopped(slug.as_str())
    }
    fn forecast_client(&self) -> psf_guard_director::forecast::ForecastClient {
        AppState::forecast_client(self)
    }
    async fn flat_history_exchange(
        &self,
        slug: &DatabaseId,
        snapshot: psf_guard_core::flat_history::SnapshotRequest,
        results: Vec<psf_guard_core::flat_history::AcknowledgeResult>,
    ) -> Result<FlatExchange, AppError> {
        let catalog = AppState::get_database(self, slug).ok_or(AppError::NotFound)?;
        psf_guard_sync::flat_history::director_exchange(catalog, snapshot, results).await
    }
    async fn receive_director_image(
        self: &Arc<Self>,
        slug: &DatabaseId,
        headers: axum::http::HeaderMap,
        multipart: axum::extract::Multipart,
    ) -> Result<UploadAnswer, AppError> {
        let catalog = AppState::get_database(self, slug).ok_or(AppError::NotFound)?;
        psf_guard_sync::remote_upload::receive_director_image(
            self.clone(),
            catalog,
            headers,
            multipart,
        )
        .await
    }
    fn refresh_stacks_after_sync(&self, slug: &DatabaseId) {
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
        settings: &psf_guard_core::alert_settings::AlertSettings,
        alert: &psf_guard_core::alert_message::Alert,
    ) -> Vec<psf_guard_core::alert_message::Delivery> {
        psf_guard_catalog::alerts::deliver::send_to_all(settings, alert).await
    }
    async fn push_planning(
        &self,
        local_path: PathBuf,
        local_id: String,
        peer: &psf_guard_core::db_registry::PeerEntry,
    ) -> anyhow::Result<PlanningPush> {
        use psf_guard_sync::client::{sync_remote, RemoteDirection, RemoteSyncOptions};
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
            stop: psf_stacking::concurrency::Stop::new(),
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
        psf_guard_settings::star_detection::store_plugin_snapshot(
            self,
            RecordSource::DirectorPlugin,
            catalog_id,
            request,
        )
        .await
    }
    fn stage_ts_planning(
        &self,
        slug: &DatabaseId,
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
                slug.clone(),
                psf_guard_sync::scheduler_sync::ts_planning_request(slug.as_str()),
                snapshot.clone(),
                fingerprint,
                result,
            )?;
            Ok(record.id)
        };
        store().inspect_err(|_| previews.remove_source_snapshot(&snapshot))
    }
    fn discard_ts_planning(&self, slug: &DatabaseId, transfer: &str) {
        let _ = self.transfers.previews.discard(transfer, slug);
    }
    async fn send_ts_planning(
        self: &Arc<Self>,
        slug: &DatabaseId,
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
                    && r.local_db_id == *slug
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
                stop: psf_stacking::concurrency::Stop::new(),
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
