//! A database's imported copies in Settings: lights catalogued twice, once
//! as Target Scheduler recorded them and once by an import of the same
//! file, and the merge that removes the copies and the empty projects the
//! import made (#1100). See [`psf_guard_frames::imported_copies`].
//!
//! - **Check** (`GET …/imported-copies`) plans on its own read-only
//!   connection. It writes nothing.
//! - **Merge** (`POST …/imported-copies/merge` with the check's digest)
//!   plans again in one transaction. When the plan matches, it copies the
//!   database beside itself and applies; when the catalog changed since the
//!   check, it copies and changes nothing and returns the new plan.

use std::sync::Arc;

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};

use crate::host::CatalogHost;
use crate::organized::RouteCatalog;
use crate::planning::PlanningLinks;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::host::ServerSettings;
use psf_guard_frames::commands::reject_removal::RemovedFrame;
use psf_guard_frames::imported_copies::{self, FoldOutcome, FoldPlan, Keepers};

/// What the check found.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct ImportedCopiesReport {
    #[serde(flatten)]
    pub plan: FoldPlan,
    /// Whether this server can write the database file.
    pub writable: bool,
}

#[derive(Debug, Deserialize)]
pub struct MergeRequest {
    pub digest: String,
}

/// How a merge ended.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ImportedCopiesMerge")]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MergeOutcome {
    Merged {
        #[serde(flatten)]
        plan: FoldPlan,
        backup_path: Option<String>,
    },
    /// The catalog changed since the check, so nothing changed.
    Changed { preview: ImportedCopiesReport },
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::InternalError(format!("{error:#}"))
}

/// Frames a collaboration report names, and projects a plan links: none
/// without Director.
async fn keepers<H: PlanningLinks>(state: &H) -> Result<Keepers, AppError> {
    let reported = state.reported_image_guids().await.map_err(|error| {
        AppError::InternalError(format!("reading collaboration reports: {error}"))
    })?;
    let planned_projects = state
        .planned_project_guids()
        .await
        .map_err(|error| AppError::InternalError(format!("reading Director plans: {error}")))?;
    Ok(Keepers {
        reported,
        planned_projects,
    })
}

/// `GET /api/db/{db_id}/imported-copies` — lights an import catalogued
/// beside Target Scheduler's records of them. Read only.
pub async fn report<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<ImportedCopiesReport>>, AppError> {
    let keepers = keepers(&*state).await?;
    let ctx = Arc::clone(&ctx.0);
    let report = tokio::task::spawn_blocking(move || -> anyhow::Result<ImportedCopiesReport> {
        Ok(ImportedCopiesReport {
            plan: ctx
                .catalog()
                .read_blocking(|conn| imported_copies::plan(conn, &keepers))?,
            writable: !ctx.catalog().is_read_only(),
        })
    })
    .await
    .map_err(failed)?
    .map_err(failed)?;
    Ok(Json(ApiResponse::success(report)))
}

/// `POST /api/db/{db_id}/imported-copies/merge` with `{digest}` — copy the
/// database beside itself, then remove the copies and the empty projects
/// the import made. Runs off the request path on its own connection.
pub async fn merge<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Json(request): Json<MergeRequest>,
) -> Result<Json<ApiResponse<MergeOutcome>>, AppError> {
    state.require_database_management()?;
    let keepers = keepers(&*state).await?;
    let db_id = ctx.catalog().id.clone();
    let ctx = Arc::clone(&ctx.0);
    let outcome = tokio::task::spawn_blocking(move || -> anyhow::Result<MergeOutcome> {
        let database_path = ctx.catalog().database_path.clone();
        let path = std::path::Path::new(&database_path);
        let repaired = {
            let _guard = ctx
                .organization_lock()
                .lock()
                .map_err(|_| anyhow::anyhow!("the catalog's organization lock is poisoned"))?;
            ctx.catalog().write_blocking(|conn| {
                imported_copies::repair_on(conn, path, Some(&request.digest), &keepers)
            })?
        };
        let plan = match repaired.outcome {
            FoldOutcome::Changed(plan) => {
                return Ok(MergeOutcome::Changed {
                    preview: ImportedCopiesReport {
                        plan,
                        writable: !ctx.catalog().is_read_only(),
                    },
                });
            }
            FoldOutcome::Folded(plan) => plan,
        };
        if !plan.is_empty() {
            let removed: Vec<RemovedFrame> = plan
                .removed()
                .map(|light| RemovedFrame {
                    image_id: light.id,
                    guid: light.guid.clone(),
                    project_id: light.project_id,
                    target_id: light.target_id,
                })
                .collect();
            crate::reject_removal::after_change(&*ctx, &removed);
            for project in &plan.projects {
                crate::project_removal::after_removal(&*ctx, project.id, &[]);
            }
        }
        Ok(MergeOutcome::Merged {
            plan,
            backup_path: repaired.backup.map(|backup| backup.display().to_string()),
        })
    })
    .await
    .map_err(failed)?
    .map_err(failed)?;
    if let MergeOutcome::Merged {
        plan,
        backup_path: Some(backup),
    } = &outcome
    {
        tracing::info!(
            db = %db_id,
            groups = plan.groups.len(),
            projects = plan.projects.len(),
            backup = %backup,
            "removed imported copies of Target Scheduler's lights"
        );
        state.refresh_automatic_stacks(
            &db_id,
            psf_guard_stack_preview::automatic::RefreshReason::Sync,
        );
    }
    Ok(Json(ApiResponse::success(outcome)))
}
