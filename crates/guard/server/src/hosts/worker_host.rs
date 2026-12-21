//! The server state as the host the worker routes run in.

use crate::state::AppState;

impl psf_guard_workers::workers::routes::WorkerHost for AppState {
    fn workers(&self) -> &psf_guard_workers::workers::Workers {
        &self.jobs.workers
    }

    fn cache_root(&self) -> &std::path::Path {
        self.storage_roots.cache.as_path()
    }
}
