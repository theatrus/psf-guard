//! What stack previews read from the server, and the server work they
//! start. The server implements [`StackHost`] in `server/stack_host.rs`;
//! stack previews take any `StackHost` rather than the server's whole state.

use std::sync::Arc;
use std::time::Duration;

use crate::server::database_context::DatabaseContext;

/// The server, as stack previews see it.
pub trait StackHost: crate::server::extract::DatabaseLookup + Send + Sync + 'static {
    /// The builds, compositions and processing runs, and the line they
    /// wait in.
    fn stack_previews(&self) -> &super::StackPreviewManager;
    /// The scheduled stack refreshes.
    fn auto_stacks(&self) -> &super::automatic::AutomaticStackRefresh;
    /// The remote workers and the tools on this computer.
    fn workers(&self) -> &crate::server::workers::Workers;
    /// Plate solving, its catalogs and their settings.
    fn astrometry(&self) -> &Arc<crate::astrometry::AstrometryContext>;
    /// The server's stop: whether it is stopping, and work it waits for.
    fn shutdown(&self) -> &Arc<crate::shutdown::Shutdown>;
    /// Whether this server lets people change its databases.
    fn database_management_allowed(&self) -> bool;
    /// How the server encodes image previews.
    fn image_preview_encoding(&self) -> crate::preview_format::PreviewEncoding;
    /// Every open database.
    fn all_databases(&self) -> Vec<Arc<DatabaseContext>>;
    /// The server's runtime, for work started outside it.
    fn runtime(&self) -> Option<tokio::runtime::Handle>;
    /// How many workers this computer gives heavy work.
    fn worker_policy(&self) -> crate::concurrency::WorkerPolicy;
    /// Workers for one job at `priority`, up to `wanted`.
    fn lease_workers(
        &self,
        priority: crate::concurrency::Priority,
        wanted: usize,
    ) -> crate::concurrency::WorkerLease;
    /// Marks work a person started, which background work yields to.
    fn begin_interactive_job(&self) -> crate::server::state::InteractiveJobGuard;
    /// As [`StackHost::begin_interactive_job`], with the name the job line
    /// shows.
    fn begin_named_interactive_job(
        &self,
        name: impl Into<String>,
    ) -> crate::server::state::InteractiveJobGuard;
    /// Whether work a person started is running.
    fn interactive_job_active(&self) -> bool;
    /// The name of the interactive work running, if any.
    fn interactive_job_name(&self) -> Option<String>;
    /// Records that interactive work ended `ago`, for tests of the wait
    /// after it.
    fn interactive_ended_ago(&self, ago: Duration);
    /// Waits while interactive work runs, napping `nap` at a time; `note`
    /// receives what it waits for. False when the server stops.
    fn wait_for_interactive_work(&self, nap: Duration, note: impl FnMut(Option<&str>)) -> bool;
    /// Queues an image preview to be drawn.
    fn enqueue_preview(self: &Arc<Self>, job: crate::server::preview_queue::GenJob);
}
