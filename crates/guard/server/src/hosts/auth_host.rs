//! The server state as the host the auth routes run in.

use crate::state::AppState;

impl psf_guard_auth::AuthHost for AppState {
    fn access(&self) -> &psf_guard_auth::access::Access {
        &self.access
    }
    fn preferences_lock(&self) -> &std::sync::Mutex<()> {
        &self.registry.user_preferences_write
    }
}
