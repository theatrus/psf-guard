//! The server state as the host the install routes run in.

use crate::state::AppState;

impl psf_guard_installs::InstallHost for AppState {
    fn installs(&self) -> &psf_guard_installs::Installs {
        &self.installs
    }

    fn cache_root(&self) -> &std::path::Path {
        self.storage_roots.cache.as_path()
    }

    fn noise_model_changed(&self) {
        self.jobs.workers.forget_local_offers();
    }

    fn sky_maps_changed(&self) {
        psf_guard_director::forget_sky_maps(self);
    }
}
