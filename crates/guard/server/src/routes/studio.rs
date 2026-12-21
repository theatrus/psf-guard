//! PSF Studio pictures stored on the server and the Studio home folder.

use crate::*;

/// Routes under `/api/db/{db_id}`.
pub(super) fn db_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/studio-documents",
            get(psf_guard_studio_pictures::document_routes::list_route)
                .post(psf_guard_studio_pictures::document_routes::create_route)
                .layer(DefaultBodyLimit::max(
                    psf_guard_studio_pictures::studio_documents::MAX_DOCUMENT_BYTES + 1024 * 1024,
                )),
        )
        .route(
            "/studio-documents/files/{sha}",
            get(psf_guard_studio_pictures::document_routes::file_route)
                .head(psf_guard_studio_pictures::document_routes::file_route)
                .put(psf_guard_studio_pictures::document_routes::upload_route)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/studio-documents/{id}",
            get(psf_guard_studio_pictures::document_routes::record_route)
                .put(psf_guard_studio_pictures::document_routes::save_route)
                .patch(psf_guard_studio_pictures::document_routes::rename_route)
                .delete(psf_guard_studio_pictures::document_routes::delete_route)
                .layer(DefaultBodyLimit::max(
                    psf_guard_studio_pictures::studio_documents::MAX_DOCUMENT_BYTES + 1024 * 1024,
                )),
        )
        .route(
            "/studio-documents/{id}/revisions/{revision}",
            get(psf_guard_studio_pictures::document_routes::revision_route),
        )
        .route(
            "/studio-documents/{id}/exports",
            post(psf_guard_studio_pictures::document_routes::export_route),
        )
        .route(
            "/studio-documents/{id}/processing",
            get(psf_guard_stack_preview::studio_flow::processing_route),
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
        // A read, although it is a POST: see `psf_guard_auth::STUDIO_RENDER_STATUS_BATCH`.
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
        .route(
            "/studio-home",
            get(psf_guard_studio_pictures::folder_routes::get_route),
        )
        .route(
            "/studio-home/preview",
            post(psf_guard_studio_pictures::folder_routes::preview_route),
        )
        .route(
            "/studio-home/move",
            post(psf_guard_studio_pictures::folder_routes::move_route),
        )
        .route(
            "/studio-home/move/stop",
            post(psf_guard_studio_pictures::folder_routes::stop_route),
        )
        .route(
            "/studio-home/move/undo",
            post(psf_guard_studio_pictures::folder_routes::undo_route),
        )
}
