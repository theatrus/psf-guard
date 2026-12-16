//! What the server reports about itself and the work it is running.

use crate::server::*;

/// Routes under `/api`.
pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/info", get(handlers::get_server_info))
        .route("/jobs", get(jobs::get_jobs))
        .route("/update-notice", get(handlers::get_update_notice))
        .route("/previews/{kind}/{key}/stop", post(previews::stop_route))
}
