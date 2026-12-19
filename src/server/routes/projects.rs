//! Projects, targets, exposure plans and templates, and overall statistics.

use crate::server::*;

/// Routes under `/api/db/{db_id}`.
pub(super) fn db_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/projects", get(handlers::list_projects))
        .route(
            "/targets/{target_id}/comet",
            get(comets::get_target_comet)
                .put(comets::set_target_comet)
                .delete(comets::forget_target_comet),
        )
        .route(
            "/projects/{project_id}/processing-settings",
            get(exposure_groups::get_project_settings)
                .put(exposure_groups::update_project_settings),
        )
        .route(
            "/projects/{project_id}",
            put(handlers::update_project_route),
        )
        .route(
            "/projects/{project_id}/merge",
            post(handlers::merge_project_route),
        )
        .route(
            "/projects/{project_id}/removal",
            get(psf_guard_catalog::project_removal::preview::<AppState>)
                .post(psf_guard_catalog::project_removal::remove::<AppState>),
        )
        .route(
            "/deleted-projects",
            get(psf_guard_catalog::project_removal::deleted),
        )
        .route(
            "/deleted-projects/{id}/allow",
            post(psf_guard_catalog::project_removal::allow_back::<AppState>),
        )
        .route(
            "/projects/{project_id}/scheduler",
            get(scheduler::get_project_scheduler),
        )
        .route("/targets/{target_id}", put(handlers::update_target_route))
        .route(
            "/targets/{target_id}/position-from-frames",
            get(psf_guard_catalog::target_position::get_preview)
                .post(psf_guard_catalog::target_position::move_target),
        )
        .route(
            "/target-positions",
            get(psf_guard_catalog::target_positions::get_target_positions::<AppState>),
        )
        .route(
            "/target-positions/check",
            post(psf_guard_catalog::target_positions::check_target_positions::<AppState>),
        )
        .route(
            "/target-positions/move",
            post(psf_guard_catalog::target_positions::move_target_positions::<AppState>),
        )
        .route(
            "/target-positions/stop",
            post(psf_guard_catalog::target_positions::stop_target_positions::<AppState>),
        )
        .route(
            "/targets/{target_id}/exposure-plans",
            post(scheduler::create_exposure_plan),
        )
        .route(
            "/exposure-plans/{plan_id}",
            put(scheduler::update_exposure_plan),
        )
        .route(
            "/exposure-templates",
            get(scheduler::list_exposure_templates),
        )
        .route(
            "/exposure-templates/{template_id}",
            put(scheduler::update_exposure_template).delete(scheduler::delete_exposure_template),
        )
        .route("/projects/overview", get(handlers::get_projects_overview))
        .route("/targets", get(handlers::list_all_targets))
        .route("/targets/overview", get(handlers::get_targets_overview))
        .route("/stats/overall", get(handlers::get_overall_stats))
        .route(
            "/sky/coverage",
            get(psf_guard_catalog::sky_coverage::get_sky_coverage),
        )
        .route(
            "/projects/{project_id}/targets",
            get(handlers::list_targets),
        )
        .route(
            "/projects/{project_id}/mosaic",
            get(mosaic_scope::get_project_mosaic),
        )
}
