//! The overview pages: projects, targets and overall statistics.

use crate::api::*;
use crate::organized::RouteCatalog;
use crate::routes::display_project_name;
use axum::{extract::Query, Json};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_stacking::db::Database;
use psf_stacking::ids::{ProjectId, TargetId};
use psf_stacking::models::{OverallDesiredStats, ProjectDesiredStats};
use std::collections::HashMap;

// Overview API endpoints
pub async fn get_projects_overview(
    ctx: RouteCatalog,
    Query(query): Query<crate::api::ProjectListQuery>,
) -> Result<Json<ApiResponse<Vec<ProjectOverviewResponse>>>, AppError> {
    const RECENT_IMAGES_PER_PROJECT: usize = 6;

    tracing::debug!("Getting projects overview");

    ctx.read(move |ctx, conn| {
        let db = Database::new(conn);

        // Every project, or with `with_frames` only those with captured frames.
        let projects = if query.with_frames {
            psf_stacking::db::projects::with_images_and_profile(&db)
        } else {
            psf_stacking::db::projects::with_profile(&db)
        }
        .map_err(AppError::db)?;
        let navigation_metadata =
            psf_stacking::db::projects::navigation_metadata(&db).map_err(AppError::db)?;
        let scheduling_flags =
            crate::routes::scheduler::project_scheduling_flags(conn).map_err(AppError::db)?;

        let ambiguous_names =
            psf_stacking::db::projects::ambiguous_names(&db).map_err(AppError::db)?;

        // Get file existence map
        let file_existence_map: std::collections::HashMap<ProjectId, bool> = {
            let cache = ctx.files().file_check_cache.read().unwrap();
            cache.projects_with_files.clone()
        };
        let mut recent_images_by_project: HashMap<
            ProjectId,
            Vec<psf_stacking::models::RecentImageSummary>,
        > = HashMap::new();
        for image in psf_stacking::db::images::recent_by_project(&db, RECENT_IMAGES_PER_PROJECT)
            .map_err(AppError::db)?
        {
            recent_images_by_project
                .entry(image.project_id)
                .or_default()
                .push(image);
        }

        let mut response = Vec::new();

        for project_with_profile in projects {
            let project = &project_with_profile.project;
            // Get detailed stats for this project
            let stats =
                psf_stacking::db::stats::project_overview(&db, project.id).map_err(AppError::db)?;

            // Get desired values for this project
            let desired_stats = psf_stacking::db::stats::project_desired(&db, project.id)
                .unwrap_or(ProjectDesiredStats {
                    total_desired: 0,
                    total_acquired: 0,
                    total_accepted: 0,
                    rejected_count: 0,
                    filters_used: vec![],
                });

            let target_count =
                psf_stacking::db::stats::target_count(&db, project.id).map_err(AppError::db)?;

            // Get basic file statistics (simplified for performance)
            let files_found = if file_existence_map
                .get(&project.id)
                .copied()
                .unwrap_or(false)
            {
                stats.total_images // Optimistic assumption: if we think project has files, assume all files exist
            } else {
                0
            };
            let files_missing = stats.total_images - files_found;

            let span_days = match (stats.earliest_date, stats.latest_date) {
                (Some(start), Some(end)) => {
                    let days = (end - start) / 86400; // seconds to days
                    Some(days as i32)
                }
                _ => None,
            };

            let display_name =
                display_project_name(&project.name, &project.profile_id, &ambiguous_names);

            response.push(ProjectOverviewResponse {
                id: project.id,
                guid: project.guid.clone(),
                profile_id: project.profile_id.clone(),
                profile_name: project_with_profile.profile_name.clone(),
                name: project.name.clone(),
                display_name,
                description: project.description.clone(),
                has_files: file_existence_map
                    .get(&project.id)
                    .copied()
                    .unwrap_or(false),
                state: navigation_metadata
                    .get(&project.id)
                    .map(|metadata| metadata.state)
                    .unwrap_or(1),
                target_count,
                total_images: stats.total_images,
                accepted_images: stats.accepted_images,
                rejected_images: stats.rejected_images,
                pending_images: stats.pending_images,
                total_desired: desired_stats.total_desired,
                files_found,
                files_missing,
                date_range: DateRange {
                    earliest: stats.earliest_date,
                    latest: stats.latest_date,
                    span_days,
                },
                filters_used: stats.filters_used,
                recent_images: recent_images_by_project
                    .remove(&project.id)
                    .unwrap_or_default(),
                flats_handling: scheduling_flags.get(&project.id).map_or(0, |flags| flags.0),
                smart_exposure_order: scheduling_flags
                    .get(&project.id)
                    .is_some_and(|flags| flags.1),
            });
        }

        Ok(Json(ApiResponse::success(response)))
    })
    .await
}

pub async fn get_targets_overview(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<Vec<TargetOverviewResponse>>>, AppError> {
    tracing::debug!("Getting targets overview");

    // Everything this handler needs from the catalog, then the connection
    // is free. It used to be held for the whole response,
    // including a query pair per target; the Overview page asks for this and
    // the overall stats together, so a slow pass here blocked its own page.
    let (targets_data, mut spans, mut filters_by_target) = ctx
        .catalog()
        .read(|conn| {
            let db = Database::new(conn);
            Ok::<_, AppError>((
                psf_stacking::db::stats::targets_desired(&db).map_err(AppError::db)?,
                psf_stacking::db::targets::acquisition_spans(&db).map_err(AppError::db)?,
                psf_stacking::db::targets::filters(&db).map_err(AppError::db)?,
            ))
        })
        .await?;

    // Get file existence map
    let file_existence_map: std::collections::HashMap<TargetId, bool> = {
        let cache = ctx.files().file_check_cache.read().unwrap();
        cache.targets_with_files.clone()
    };

    let mut response = Vec::new();

    for target_data in targets_data {
        let (earliest, latest) = spans.remove(&target_data.target.id).unwrap_or((None, None));
        let filters = filters_by_target
            .remove(&target_data.target.id)
            .unwrap_or_default();

        let span_days = match (earliest, latest) {
            (Some(start), Some(end)) => {
                let days = (end - start) / 86400;
                Some(days as i32)
            }
            _ => None,
        };

        // Get basic file statistics (simplified for performance)
        let files_found = if file_existence_map
            .get(&target_data.target.id)
            .copied()
            .unwrap_or(false)
        {
            target_data.total_images // Optimistic assumption: if we think target has files, assume all files exist
        } else {
            0
        };
        let files_missing = target_data.total_images - files_found;

        response.push(TargetOverviewResponse {
            id: target_data.target.id,
            name: target_data.target.name.clone(),
            ra: target_data.target.ra,
            dec: target_data.target.dec,
            active: target_data.target.active,
            project_id: target_data.target.project_id,
            project_name: target_data.project_name,
            image_count: target_data.total_images,
            accepted_count: target_data.accepted_images,
            rejected_count: target_data.rejected_images,
            pending_count: target_data.pending_images,
            total_desired: target_data.total_desired,
            files_found,
            files_missing,
            has_files: file_existence_map
                .get(&target_data.target.id)
                .copied()
                .unwrap_or(false),
            date_range: DateRange {
                earliest,
                latest,
                span_days,
            },
            filters_used: filters,
            coordinates_display: format_coordinates(target_data.target.ra, target_data.target.dec),
        });
    }

    Ok(Json(ApiResponse::success(response)))
}

pub async fn get_overall_stats(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<OverallStatsResponse>>, AppError> {
    tracing::debug!("Getting overall statistics");

    ctx.read(move |ctx, conn| {
        let db = Database::new(conn);

        let stats = psf_stacking::db::stats::overall(&db).map_err(AppError::db)?;

        // Get overall desired statistics
        let desired_stats =
            psf_stacking::db::stats::overall_desired(&db).unwrap_or(OverallDesiredStats {
                total_desired: 0,
                total_acquired: 0,
                total_accepted: 0,
            });

        let span_days = match (stats.earliest_date, stats.latest_date) {
            (Some(start), Some(end)) => {
                let days = (end - start) / 86400;
                Some(days as i32)
            }
            _ => None,
        };

        // Calculate overall file statistics (simplified for performance)
        let total_files_found = if stats.active_projects > 0 {
            stats.total_images
        } else {
            0
        }; // Optimistic: assume all files exist for active projects
        let total_files_missing = stats.total_images - total_files_found;

        // For now, we'll return empty recent activity - this could be enhanced later
        let recent_activity = Vec::new();
        let night_boundary_seconds = psf_guard_core::exposure_groups::cached_night_boundary(
            ctx.stack_catalog().exposure_groups_cache(),
            conn,
        )?;

        let response = OverallStatsResponse {
            total_projects: stats.total_projects,
            active_projects: stats.active_projects,
            total_targets: stats.total_targets,
            active_targets: stats.active_targets,
            total_images: stats.total_images,
            accepted_images: stats.accepted_images,
            rejected_images: stats.rejected_images,
            pending_images: stats.pending_images,
            total_desired: desired_stats.total_desired,
            files_found: total_files_found,
            files_missing: total_files_missing,
            unique_filters: stats.unique_filters,
            date_range: DateRange {
                earliest: stats.earliest_date,
                latest: stats.latest_date,
                span_days,
            },
            recent_activity,
            night_boundary_seconds,
        };

        Ok(Json(ApiResponse::success(response)))
    })
    .await
}

/// A target's position as `RA 10h 30m 00.0s, Dec -20° 15' 00.0"`.
fn format_coordinates(ra: Option<f64>, dec: Option<f64>) -> Option<String> {
    match (ra, dec) {
        (Some(ra_hours), Some(dec_deg)) => {
            // Target Scheduler stores RA in decimal hours and Dec in degrees.
            let ra_h = ra_hours.floor();
            let ra_m = ((ra_hours - ra_h) * 60.0).floor();
            let ra_s = ((ra_hours - ra_h) * 60.0 - ra_m) * 60.0;

            let dec_sign = if dec_deg >= 0.0 { "+" } else { "-" };
            let dec_abs = dec_deg.abs();
            let dec_d = dec_abs.floor();
            let dec_m = ((dec_abs - dec_d) * 60.0).floor();
            let dec_s = ((dec_abs - dec_d) * 60.0 - dec_m) * 60.0;

            Some(format!(
                "RA {:02.0}h {:02.0}m {:04.1}s, Dec {}{:02.0}° {:02.0}' {:04.1}\"",
                ra_h, ra_m, ra_s, dec_sign, dec_d, dec_m, dec_s
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod coordinate_format_tests;
