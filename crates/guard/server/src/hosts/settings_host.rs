//! The server state as the host the Settings routes run in.

use crate::state::AppState;
use std::sync::Arc;

impl psf_guard_settings::processing_setups::SetupsHost for AppState {
    fn setups_lock(&self) -> &std::sync::Mutex<()> {
        &self.registry.processing_setups_write
    }
}

impl psf_guard_settings::stack::WorkerSettingsHost for AppState {
    fn configured_worker_policy(&self) -> psf_stacking::concurrency::WorkerPolicy {
        AppState::configured_worker_policy(self)
    }
    fn apply_worker_settings(
        &self,
        settings: Option<&psf_guard_core::db_registry::WorkerSettings>,
    ) {
        AppState::apply_worker_settings(self, settings)
    }
}

impl psf_guard_settings::storage::StorageHost for AppState {
    fn storage_status(&self) -> &std::sync::RwLock<psf_guard_settings::storage::StorageStatus> {
        &self.storage_status
    }
    fn storage_roots(&self) -> &psf_guard_core::config::StorageRoots {
        &self.storage_roots
    }
}

impl psf_guard_settings::processing::ProcessingHost for AppState {
    fn apply_processing(
        self: &Arc<Self>,
        id: &psf_stacking::ids::DatabaseId,
        choices: psf_guard_core::db_registry::ProcessingDefaults,
    ) {
        let Some(ctx) = self.get_database(id) else {
            return;
        };
        let start = choices.analyze_new_frames && !ctx.settings.analyze_new_frames.is_on();
        ctx.settings
            .analyze_new_frames
            .set(choices.analyze_new_frames);
        ctx.settings
            .pair_calibrated_copies
            .set(choices.pair_calibrated_copies);
        ctx.settings
            .scan_calibrated_copies
            .set(choices.scan_calibrated_copies);
        if start {
            psf_guard_catalog::quality_arrival::note_arrival(self, id);
        }
    }
}
