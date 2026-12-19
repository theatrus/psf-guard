//! The server as stack previews see it: [`StackHost`] for [`AppState`].

use std::sync::Arc;
use std::time::Duration;

use crate::server::database_context::DatabaseContext;
use crate::server::stack_preview::automatic::AutomaticStackRefresh;
use crate::server::stack_preview::host::StackHost;
use crate::server::stack_preview::StackPreviewManager;
use crate::server::state::{AppState, InteractiveJobGuard};

impl StackHost for AppState {
    fn stack_previews(&self) -> &StackPreviewManager {
        &self.jobs.stack_previews
    }
    fn auto_stacks(&self) -> &AutomaticStackRefresh {
        &self.jobs.auto_stacks
    }
    fn workers(&self) -> &crate::server::workers::Workers {
        &self.jobs.workers
    }
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext> {
        &self.astrometry
    }
    fn shutdown(&self) -> &Arc<crate::shutdown::Shutdown> {
        &self.shutdown
    }
    fn database_management_allowed(&self) -> bool {
        self.access.database_management_allowed()
    }
    fn image_preview_encoding(&self) -> crate::preview_format::PreviewEncoding {
        self.image_previews.encoding()
    }
    fn all_databases(&self) -> Vec<Arc<DatabaseContext>> {
        AppState::all_databases(self)
    }
    fn runtime(&self) -> Option<tokio::runtime::Handle> {
        AppState::runtime(self)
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
    fn begin_interactive_job(&self) -> InteractiveJobGuard {
        AppState::begin_interactive_job(self)
    }
    fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        AppState::begin_named_interactive_job(self, name)
    }
    fn interactive_job_active(&self) -> bool {
        AppState::interactive_job_active(self)
    }
    fn interactive_job_name(&self) -> Option<String> {
        AppState::interactive_job_name(self)
    }
    fn interactive_ended_ago(&self, ago: Duration) {
        AppState::interactive_ended_ago(self, ago)
    }
    fn wait_for_interactive_work(&self, nap: Duration, note: impl FnMut(Option<&str>)) -> bool {
        AppState::wait_for_interactive_work(self, nap, note)
    }
    fn enqueue_preview(self: &Arc<Self>, job: crate::server::preview_queue::GenJob) {
        AppState::enqueue_preview(self, job)
    }
}
