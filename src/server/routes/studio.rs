//! PSF Studio pictures stored on the server and the Studio home folder.

use crate::server::*;

/// Routes under `/api/db/{db_id}`.
pub(super) fn db_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/studio-documents",
            get(studio_documents::list_route)
                .post(studio_documents::create_route)
                .layer(DefaultBodyLimit::max(
                    psf_guard_studio_pictures::studio_documents::MAX_DOCUMENT_BYTES + 1024 * 1024,
                )),
        )
        .route(
            "/studio-documents/files/{sha}",
            get(studio_documents::file_route)
                .head(studio_documents::file_route)
                .put(studio_documents::upload_route)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/studio-documents/{id}",
            get(studio_documents::record_route)
                .put(studio_documents::save_route)
                .patch(studio_documents::rename_route)
                .delete(studio_documents::delete_route)
                .layer(DefaultBodyLimit::max(
                    psf_guard_studio_pictures::studio_documents::MAX_DOCUMENT_BYTES + 1024 * 1024,
                )),
        )
        .route(
            "/studio-documents/{id}/revisions/{revision}",
            get(studio_documents::revision_route),
        )
        .route(
            "/studio-documents/{id}/exports",
            post(studio_documents::export_route),
        )
        .route(
            "/studio-documents/{id}/processing",
            get(studio_documents::processing_route),
        )
        // The picture rendered on the server. A draft render and an export
        // are writes; the auth middleware allows them to an editor.
        .route(
            "/studio-documents/{id}/render",
            get(psf_guard_stack_preview::studio_render::routes::render_route)
                .post(psf_guard_stack_preview::studio_render::routes::render_draft_route)
                .layer(DefaultBodyLimit::max(
                    psf_guard_studio_pictures::studio_documents::MAX_DOCUMENT_BYTES + 1024 * 1024,
                )),
        )
        // A read, although it is a POST: see `auth::STUDIO_RENDER_STATUS_BATCH`.
        .route(
            "/studio-documents/render/generation-status",
            post(psf_guard_stack_preview::studio_render::routes::render_status_batch_route),
        )
        .route(
            "/studio-documents/{id}/render/status",
            get(psf_guard_stack_preview::studio_render::routes::render_status_route),
        )
        .route(
            "/studio-documents/{id}/export",
            get(psf_guard_stack_preview::studio_render::routes::export_status_route)
                .post(psf_guard_stack_preview::studio_render::routes::export_route),
        )
        .route(
            "/studio-documents/{id}/export/file",
            get(psf_guard_stack_preview::studio_render::routes::export_file_route),
        )
        // The picture's tree, and the edits a person makes on the web.
        .route(
            "/studio-documents/{id}/tree",
            get(psf_guard_stack_preview::studio_render::web_edit::tree_route),
        )
        .route(
            "/studio-documents/{id}/edit",
            post(psf_guard_stack_preview::studio_render::web_edit::edit_route),
        )
        .route(
            "/studio-documents/{id}/save",
            post(psf_guard_stack_preview::studio_render::web_edit::save_route),
        )
        .route("/studio-home", get(studio_home::get_route))
        .route("/studio-home/preview", post(studio_home::preview_route))
        .route("/studio-home/move", post(studio_home::move_route))
        .route("/studio-home/move/stop", post(studio_home::stop_route))
        .route("/studio-home/move/undo", post(studio_home::undo_route))
}
