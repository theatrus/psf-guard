//! Which catalog targets are comets.
//!
//! A target is a comet when someone marks it as one, or when its name is a
//! comet's name in Seiza's minor-body catalog, as N.I.N.A. names a target it
//! framed on a comet ("C/2025 A6 (Lemmon)"). Marking a target as not a comet
//! overrides its name. The marks are PSF Guard's own rows in the catalog,
//! keyed by the target's GUID where it has one, so they follow the target
//! through renames.
//!
//! A comet target's stacks are built twice per channel: once on the stars,
//! as for any target, and once on the comet (see `docs/STACKING_PREVIEWS.md`).

use axum::{
    extract::{Path, Query, State},
    Json,
};
use psf_stacking::ids::TargetId;
use serde::Deserialize;
use std::sync::Arc;

use crate::host::CatalogHost;
use crate::organized::RouteCatalog;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::host::ServerSettings;
use psf_guard_frames::comet_targets::*;
use psf_stacking::ids::DatabaseId;

/// The minor-body catalog, or why it could not be read.
fn catalog<H: ServerSettings>(
    state: &H,
) -> Result<Arc<seiza::minor_bodies::MinorBodyCatalog>, String> {
    state.astrometry().minor_body_catalog()
}

/// `GET /api/db/{db}/targets/{target_id}/comet`
pub async fn get_target_comet<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db, target_id)): Path<(DatabaseId, TargetId)>,
) -> Result<Json<ApiResponse<TargetComet>>, AppError> {
    let comets = tokio::task::spawn_blocking(move || {
        let catalog = catalog(&*state);
        let conn = ctx.catalog().reader();
        Ok::<_, AppError>(target_comet(
            &conn,
            catalog.as_deref().map_err(String::as_str),
            target_id,
        )?)
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(comets)))
}

/// A target's mark, as a request sets it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CometMark {
    /// The comet's name or designation, as the catalog has it. `null` marks
    /// the target as not a comet.
    pub comet: Option<String>,
}

/// `PUT /api/db/{db}/targets/{target_id}/comet`: mark the target as a comet,
/// or as not one. A name is checked against the minor-body catalog and
/// stored as the catalog writes it.
pub async fn set_target_comet<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db, target_id)): Path<(DatabaseId, TargetId)>,
    Json(mark): Json<CometMark>,
) -> Result<Json<ApiResponse<TargetComet>>, AppError> {
    let comets = tokio::task::spawn_blocking(move || {
        let catalog = catalog(&*state);
        let comet = match mark.comet.as_deref().map(str::trim) {
            None => None,
            Some("") => {
                return Err(AppError::BadRequest(
                    "Enter a comet's name, or mark the target as not a comet.".into(),
                ))
            }
            Some(name) => {
                let catalog = catalog.as_deref().map_err(|error| {
                    AppError::BadRequest(format!(
                        "The minor-body catalog could not be read, so the comet cannot be checked: {error}"
                    ))
                })?;
                Some(
                    psf_stacking::comet::find(catalog, name)
                        .map_err(AppError::BadRequest)?
                        .name
                        .clone(),
                )
            }
        };
        ctx.catalog().write_blocking(|conn| {
            store_mark(conn, target_id, comet.as_deref())?;
            Ok::<_, AppError>(target_comet(
                conn,
                catalog.as_deref().map_err(String::as_str),
                target_id,
            )?)
        })
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(comets)))
}

/// `DELETE /api/db/{db}/targets/{target_id}/comet`: remove the mark, so the
/// target's name decides again.
pub async fn forget_target_comet<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Path((_db, target_id)): Path<(DatabaseId, TargetId)>,
) -> Result<Json<ApiResponse<TargetComet>>, AppError> {
    let comets = tokio::task::spawn_blocking(move || {
        let catalog = catalog(&*state);
        ctx.catalog().write_blocking(|conn| {
            forget_mark(conn, target_id)?;
            Ok::<_, AppError>(target_comet(
                conn,
                catalog.as_deref().map_err(String::as_str),
                target_id,
            )?)
        })
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(comets)))
}

#[derive(Debug, Deserialize)]
pub struct CometSearch {
    /// Part of a comet's name or designation.
    pub q: String,
    /// Unix milliseconds the positions are for; now when absent.
    #[serde(default)]
    pub at: Option<i64>,
}

/// `GET /api/comets?q=`: comets whose names contain `q`, with where each is
/// and how bright the catalog predicts it.
pub async fn search_comets<H: CatalogHost>(
    State(state): State<Arc<H>>,
    Query(search): Query<CometSearch>,
) -> Result<Json<ApiResponse<Vec<CometMatch>>>, AppError> {
    let at_seconds = match search.at {
        Some(ms) if (0..=4_102_444_800_000).contains(&ms) => ms as f64 / 1000.0,
        Some(_) => return Err(AppError::BadRequest("at must be Unix milliseconds".into())),
        None => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs_f64())
            .unwrap_or(0.0),
    };
    let found = tokio::task::spawn_blocking(move || {
        let catalog = catalog(&*state).map_err(|error| {
            AppError::NotFoundMessage(format!(
                "Comet search needs the Seiza minor-body catalog on this server: {error}"
            ))
        })?;
        let found = find_comets(
            &catalog,
            &search.q,
            at_seconds,
            psf_stacking::comet::SEARCH_LIMIT,
        );
        Ok::<_, AppError>(found)
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(found)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use seiza::minor_bodies::{MinorBody, MinorBodyCatalog, MinorBodyKind};

    fn catalog() -> MinorBodyCatalog {
        MinorBodyCatalog::new(vec![MinorBody {
            kind: MinorBodyKind::Comet,
            name: "C/2025 A6 (Lemmon)".into(),
            epoch_jd: 2_460_985.5,
            q_or_a: 0.53,
            eccentricity: 0.996,
            inclination_deg: 143.6,
            node_deg: 108.1,
            arg_perihelion_deg: 132.9,
            mean_anomaly_deg: 0.0,
            h_mag: 7.0,
            slope: 10.0,
        }])
    }

    fn fixture() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE target (Id INTEGER PRIMARY KEY, name TEXT, guid TEXT);
             INSERT INTO target VALUES (1, 'C/2025 A6 (Lemmon)', 'AAA-1');
             INSERT INTO target VALUES (2, 'Lemmon tonight', 'bbb-2');
             INSERT INTO target VALUES (3, 'M31', NULL);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn a_target_named_for_a_comet_is_one_until_marked_otherwise() {
        let conn = fixture();
        let catalog = catalog();
        let comet = target_comet(&conn, Ok(&catalog), TargetId(1)).unwrap();
        assert_eq!(comet.comet.as_deref(), Some("C/2025 A6 (Lemmon)"));
        assert_eq!(comet.source, Some(CometSource::Name));

        store_mark(&conn, TargetId(1), None).unwrap();
        let comet = target_comet(&conn, Ok(&catalog), TargetId(1)).unwrap();
        assert_eq!(comet.comet, None);
        assert_eq!(comet.source, Some(CometSource::NotAComet));
        assert_eq!(comet.named_comet.as_deref(), Some("C/2025 A6 (Lemmon)"));

        forget_mark(&conn, TargetId(1)).unwrap();
        assert_eq!(
            target_comet(&conn, Ok(&catalog), TargetId(1))
                .unwrap()
                .source,
            Some(CometSource::Name)
        );
    }

    #[test]
    fn a_mark_makes_any_target_a_comet_and_is_kept_by_guid_or_id() {
        let conn = fixture();
        let catalog = catalog();
        assert_eq!(
            target_comet(&conn, Ok(&catalog), TargetId(2))
                .unwrap()
                .source,
            None
        );
        store_mark(&conn, TargetId(2), Some("C/2025 A6 (Lemmon)")).unwrap();
        store_mark(&conn, TargetId(3), Some("C/2025 A6 (Lemmon)")).unwrap();
        let keys: Vec<String> = conn
            .prepare("SELECT target_key FROM psf_guard_comet_target ORDER BY target_key")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(keys, ["guid:bbb-2", "id:3"]);
        let comet = target_comet(&conn, Ok(&catalog), TargetId(2)).unwrap();
        assert_eq!(comet.comet.as_deref(), Some("C/2025 A6 (Lemmon)"));
        assert_eq!(comet.source, Some(CometSource::Chosen));
        assert_eq!(comet.named_comet, None);
    }

    #[test]
    fn without_the_catalog_a_mark_still_reads_and_the_reason_is_given() {
        let conn = fixture();
        store_mark(&conn, TargetId(2), Some("C/2025 A6 (Lemmon)")).unwrap();
        let comet = target_comet(&conn, Err("not installed"), TargetId(2)).unwrap();
        assert_eq!(comet.comet.as_deref(), Some("C/2025 A6 (Lemmon)"));
        assert_eq!(comet.catalog_error.as_deref(), Some("not installed"));
        assert_eq!(
            target_comet(&conn, Err("not installed"), TargetId(1))
                .unwrap()
                .source,
            None
        );
        assert!(matches!(
            target_comet(&conn, Ok(&catalog()), TargetId(99)),
            Err(psf_guard_frames::error::Error::TargetNotFound(TargetId(99)))
        ));
    }
}
