//! The AstroBin acquisition CSV: a per-target or per-project export, and
//! the filter-id settings it needs.
//!
//! The export is read-only and small, so both routes answer in the request
//! (on a blocking thread with their own read-only connection, as the zip
//! export does). The JSON route feeds the dialog's preview; the `.csv`
//! route is the download link. The settings block lives in the registry
//! with the other process-global preferences: GET is open to viewers so
//! the dialog can show which filters still need an id, PUT lands in
//! `requires_write`.

use axum::{
    extract::{Query, State},
    http::header,
    Json,
};
use psf_guard_core::host::require_registry_path;
use psf_stacking::ids::{ProjectId, TargetId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::host::CatalogHost;
use crate::organized::RouteCatalog;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::db_registry::{AstroBinSettings, DbRegistry};
use psf_guard_core::host::update_registry;
use psf_guard_core::job_line::latest::LatestRequests;
use psf_guard_import::astrobin::{
    AstroBinDetail, AstroBinExport, AstroBinExportRequest, AstroBinFilterEntry, SeenFilter,
};

/// The server that previews AstroBin exports.
pub trait AstroBinHost: CatalogHost {
    /// The AstroBin export previews, by catalog: a newer one stops the last.
    fn astrobin_previews(&self) -> &LatestRequests<String>;
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "AstroBinSettings")]
pub struct AstroBinSettingsResponse {
    /// Filter name to AstroBin equipment id. Never absent: an unconfigured
    /// registry has an empty map.
    pub filter_ids: BTreeMap<String, u32>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateAstroBinSettingsRequest {
    /// The whole map; an entry left out is forgotten.
    pub filter_ids: BTreeMap<String, u32>,
}

fn filter_ids<H: CatalogHost>(state: &H) -> Result<BTreeMap<String, u32>, AppError> {
    // A server without a persistent registry has no ids to offer; the
    // export still works, with blank filter cells.
    let Ok(path) = require_registry_path(state) else {
        return Ok(BTreeMap::new());
    };
    let registry = DbRegistry::load_or_init(&path)
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    Ok(registry
        .astrobin
        .map(|settings| settings.filter_ids)
        .unwrap_or_default())
}

/// GET /api/settings/astrobin
pub async fn get_astrobin_settings<H: CatalogHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<AstroBinSettingsResponse>>, AppError> {
    Ok(Json(ApiResponse::success(AstroBinSettingsResponse {
        filter_ids: filter_ids(&*state)?,
    })))
}

/// PUT /api/settings/astrobin
pub async fn update_astrobin_settings<H: CatalogHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<UpdateAstroBinSettingsRequest>,
) -> Result<Json<ApiResponse<AstroBinSettingsResponse>>, AppError> {
    let filter_ids: BTreeMap<String, u32> = request
        .filter_ids
        .into_iter()
        .map(|(name, id)| (name.trim().to_string(), id))
        .filter(|(name, id)| !name.is_empty() && *id > 0)
        .collect();
    // An empty map is what an absent block already means; storing nothing
    // keeps the registry clean for older builds reading the same file.
    let stored = (!filter_ids.is_empty()).then(|| AstroBinSettings {
        filter_ids: filter_ids.clone(),
    });
    update_registry(&state, |registry| {
        registry.astrobin = stored;
        Ok(())
    })
    .await?;
    Ok(Json(ApiResponse::success(AstroBinSettingsResponse {
        filter_ids,
    })))
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "AstroBinFilterMap")]
pub struct AstroBinFilterMapResponse {
    /// The catalog's own filter map, oldest entry first.
    pub entries: Vec<AstroBinFilterEntry>,
    /// The filter names the catalog's lights carry, for the dialog to offer.
    pub seen: Vec<SeenFilter>,
}

fn seen_filters(
    cache: &std::sync::Mutex<psf_guard_core::exposure_groups::ProjectExposureGroupsCache>,
    conn: &rusqlite::Connection,
) -> Result<Vec<SeenFilter>, AppError> {
    let boundary = psf_guard_core::exposure_groups::cached_night_boundary(cache, conn)?;
    psf_guard_import::astrobin::seen_filters(conn, boundary)
        .map_err(|error| AppError::InternalError(format!("reading filter names: {error:#}")))
}

#[derive(Debug, Deserialize)]
pub struct UpdateAstroBinFilterMapRequest {
    /// The whole map; an entry left out is forgotten.
    pub entries: Vec<AstroBinFilterEntry>,
}

/// `GET /api/db/{db_id}/astrobin/filters` — what each filter name meant on
/// this catalog's rig, and when.
pub async fn get_astrobin_filters(
    ctx: RouteCatalog,
) -> Result<Json<ApiResponse<AstroBinFilterMapResponse>>, AppError> {
    let cache = Arc::clone(ctx.stack_catalog().exposure_groups_cache());
    ctx.catalog()
        .read(move |conn| {
            let entries =
                psf_guard_import::astrobin::load_filter_entries(conn).map_err(|error| {
                    AppError::InternalError(format!("reading the filter map: {error:#}"))
                })?;
            let seen = seen_filters(&cache, conn)?;
            Ok(Json(ApiResponse::success(AstroBinFilterMapResponse {
                entries,
                seen,
            })))
        })
        .await
}

/// `PUT /api/db/{db_id}/astrobin/filters` — replace the catalog's filter
/// map. A catalog row edit: an editor's work, with no database-management
/// gate, which guards paths a client names.
pub async fn update_astrobin_filters(
    ctx: RouteCatalog,
    Json(request): Json<UpdateAstroBinFilterMapRequest>,
) -> Result<Json<ApiResponse<AstroBinFilterMapResponse>>, AppError> {
    let cache = Arc::clone(ctx.stack_catalog().exposure_groups_cache());
    ctx.catalog()
        .write(move |conn| {
            let entries = psf_guard_import::astrobin::save_filter_entries(conn, &request.entries)
                .map_err(|error| AppError::BadRequest(format!("{error:#}")))?;
            let seen = seen_filters(&cache, conn)?;
            Ok(Json(ApiResponse::success(AstroBinFilterMapResponse {
                entries,
                seen,
            })))
        })
        .await
}

#[derive(Debug, Deserialize)]
pub struct AstroBinExportQuery {
    pub project_id: Option<ProjectId>,
    pub target_id: Option<TargetId>,
    /// Count ungraded lights too. Rejects never count.
    #[serde(default)]
    pub include_pending: bool,
    #[serde(default)]
    pub detail: AstroBinDetail,
}

async fn build<H: CatalogHost>(
    state: &H,
    ctx: &RouteCatalog,
    query: AstroBinExportQuery,
    stop: psf_stacking::concurrency::Stop,
) -> Result<AstroBinExport, AppError> {
    if query.project_id.is_none() && query.target_id.is_none() {
        return Err(AppError::BadRequest(
            "give a target_id or a project_id to export".into(),
        ));
    }
    let filter_ids = filter_ids(state)?;
    let request = AstroBinExportRequest {
        project_id: query.project_id,
        target_id: query.target_id,
        include_pending: query.include_pending,
        detail: query.detail,
        exclude_uncalibrated: psf_stacking::calibration::exclude_uncalibrated_enabled(),
    };
    // Full detail reads frames from disk, and so does leaving out the
    // lights that can't be calibrated; only they need the folder index.
    // Otherwise essentials answers from the catalog alone.
    let needs_tree = query.detail == AstroBinDetail::Full || request.exclude_uncalibrated;
    let ctx = Arc::clone(&ctx.0);
    tokio::task::spawn_blocking(move || {
        // A cold folder index scans storage: off the async runtime.
        let directory_tree = needs_tree
            .then(|| crate::refresh::directory_tree(&*ctx))
            .transpose()
            .map_err(|error| anyhow::anyhow!("indexing image folders: {error}"))?;
        anyhow::ensure!(!stop.requested(), "the export preview was stopped");
        psf_guard_import::astrobin::export(
            ctx.catalog(),
            directory_tree.as_deref(),
            &filter_ids,
            &request,
        )
    })
    .await
    .map_err(|error| AppError::InternalError(format!("export task: {error}")))?
    .map_err(|error| AppError::InternalError(format!("AstroBin export: {error:#}")))
}

/// `GET /api/db/{db_id}/astrobin-export` — the rows, the CSV, and what
/// still needs a filter id, for the dialog. It is the dialog's preview: a
/// newer request from the database's dialog replaces it, and a replaced
/// request answers with a conflict.
pub async fn get_astrobin_export<H: AstroBinHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Query(query): Query<AstroBinExportQuery>,
) -> Result<Json<ApiResponse<AstroBinExport>>, AppError> {
    let run = state.astrobin_previews().start(
        state.as_ref(),
        ctx.catalog().id.to_string(),
        format!("Previewing an AstroBin export from {}", ctx.catalog().name),
    );
    let export = build(&*state, &ctx, query, run.stop().clone()).await;
    if !run.is_latest() {
        return Err(AppError::Conflict(
            "A newer AstroBin export preview replaced this one.".into(),
        ));
    }
    if run.stop().requested() {
        return Err(AppError::Conflict(
            "This AstroBin export preview was stopped before it finished.".into(),
        ));
    }
    let export = export?;
    Ok(Json(ApiResponse::success(export)))
}

/// `GET /api/db/{db_id}/astrobin-export.csv` — the same export as a file.
pub async fn get_astrobin_csv<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Query(query): Query<AstroBinExportQuery>,
) -> Result<axum::response::Response, AppError> {
    let export = build(&*state, &ctx, query, psf_stacking::concurrency::Stop::new()).await?;
    axum::response::Response::builder()
        .header(header::CONTENT_TYPE, "text/csv; charset=utf-8")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{}\"", export.filename),
        )
        .body(axum::body::Body::from(export.csv))
        .map_err(|error| AppError::InternalError(format!("building response: {error}")))
}
