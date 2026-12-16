//! Removing rejected frames and restoring removed ones.

use crate::server::*;

/// Routes under `/api/db/{db_id}`.
pub(super) fn db_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/rejects/removal", get(reject_removal::get_status))
        .route("/rejects/removal/stop", post(reject_removal::stop_removal))
        .route("/rejects/removal/preview", post(reject_removal::preview))
        .route("/rejects/removal/apply", post(reject_removal::apply))
        .route("/rejects/removed", get(reject_removal::removed))
        .route("/rejects/removed/restore", post(reject_removal::restore))
        .route("/rejects/trash/empty", post(reject_removal::empty_trash))
        .route("/rejects/removed/purge", post(reject_removal::purge))
}
