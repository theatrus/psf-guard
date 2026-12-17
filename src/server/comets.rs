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
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use super::{api::ApiResponse, extract::DbContext, handlers::AppError, state::AppState};

const TABLE: &str = "psf_guard_comet_target";

/// What makes a target a comet, or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "TargetCometSource")]
#[serde(rename_all = "snake_case")]
pub enum CometSource {
    /// Someone marked the target as this comet.
    Chosen,
    /// The target's name is the comet's name in the catalog.
    Name,
    /// Someone marked the target as not a comet.
    NotAComet,
}

/// A target's comet, as the Stacks page and the build read it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct TargetComet {
    /// The comet's name as the minor-body catalog has it; absent when the
    /// target is not a comet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub comet: Option<String>,
    /// Why the target is, or is not, a comet. Absent for a target nothing
    /// marks and whose name is no comet's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source: Option<CometSource>,
    /// The comet the target's name gives, even when a mark overrides it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub named_comet: Option<String>,
    /// Why the minor-body catalog could not be read, when it could not.
    /// Without it no name matches, and a marked comet cannot be stacked on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub catalog_error: Option<String>,
}

/// The key a target's mark is stored under: its GUID, or its row id in a
/// catalog whose targets have none.
fn target_key(conn: &Connection, target_id: i32) -> Result<String, AppError> {
    let has_guid = crate::renamed_lights::has_column(conn, "target", "guid");
    let sql = if has_guid {
        "SELECT guid FROM target WHERE Id=?1"
    } else {
        "SELECT NULL FROM target WHERE Id=?1"
    };
    let guid: Option<String> = conn
        .query_row(sql, [target_id], |row| row.get(0))
        .optional()
        .map_err(AppError::db)?
        .ok_or(AppError::NotFound)?;
    Ok(
        match guid
            .as_deref()
            .map(str::trim)
            .filter(|guid| !guid.is_empty())
        {
            Some(guid) => format!("guid:{}", guid.to_ascii_lowercase()),
            None => format!("id:{target_id}"),
        },
    )
}

fn table_exists(conn: &Connection) -> Result<bool, AppError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [TABLE],
        |row| row.get(0),
    )
    .map_err(AppError::db)
}

/// The mark stored for a target: `Some(Some(name))` for a comet,
/// `Some(None)` for "not a comet", `None` for no mark.
fn stored_mark(conn: &Connection, target_id: i32) -> Result<Option<Option<String>>, AppError> {
    if !table_exists(conn)? {
        return Ok(None);
    }
    let key = target_key(conn, target_id)?;
    conn.query_row(
        "SELECT comet FROM psf_guard_comet_target WHERE target_key=?1",
        [key],
        |row| row.get::<_, Option<String>>(0),
    )
    .optional()
    .map_err(AppError::db)
}

fn target_name(conn: &Connection, target_id: i32) -> Result<String, AppError> {
    conn.query_row("SELECT name FROM target WHERE Id=?1", [target_id], |row| {
        row.get::<_, Option<String>>(0)
    })
    .optional()
    .map_err(AppError::db)?
    .ok_or(AppError::NotFound)
    .map(Option::unwrap_or_default)
}

/// A target's comet: its mark, else what its name gives.
pub fn target_comet(
    conn: &Connection,
    catalog: Result<&seiza::minor_bodies::MinorBodyCatalog, &str>,
    target_id: i32,
) -> Result<TargetComet, AppError> {
    let name = target_name(conn, target_id)?;
    let mark = stored_mark(conn, target_id)?;
    let named_comet = catalog
        .ok()
        .and_then(|catalog| crate::comet::named_by(catalog, &name))
        .map(|body| body.name.clone());
    let (comet, source) = match mark {
        Some(Some(comet)) => (Some(comet), Some(CometSource::Chosen)),
        Some(None) => (None, Some(CometSource::NotAComet)),
        None => match &named_comet {
            Some(comet) => (Some(comet.clone()), Some(CometSource::Name)),
            None => (None, None),
        },
    };
    Ok(TargetComet {
        comet,
        source,
        named_comet,
        catalog_error: catalog.err().map(str::to_owned),
    })
}

/// Store a target's mark: a comet's catalog name, or `None` for "not a
/// comet".
fn store_mark(conn: &Connection, target_id: i32, comet: Option<&str>) -> Result<(), AppError> {
    let key = target_key(conn, target_id)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS psf_guard_comet_target (
            target_key TEXT PRIMARY KEY,
            comet TEXT,
            marked_at INTEGER NOT NULL
        )",
    )
    .map_err(AppError::db)?;
    conn.execute(
        "INSERT INTO psf_guard_comet_target(target_key,comet,marked_at)
         VALUES (?1,?2,strftime('%s','now'))
         ON CONFLICT(target_key) DO UPDATE SET comet=excluded.comet, marked_at=excluded.marked_at",
        params![key, comet],
    )
    .map_err(AppError::db)?;
    Ok(())
}

/// Remove a target's mark, so its name decides again.
fn forget_mark(conn: &Connection, target_id: i32) -> Result<(), AppError> {
    if !table_exists(conn)? {
        return Ok(());
    }
    let key = target_key(conn, target_id)?;
    conn.execute(
        "DELETE FROM psf_guard_comet_target WHERE target_key=?1",
        [key],
    )
    .map_err(AppError::db)?;
    Ok(())
}

/// The minor-body catalog, or why it could not be read.
fn catalog(state: &AppState) -> Result<Arc<seiza::minor_bodies::MinorBodyCatalog>, String> {
    state.astrometry.minor_body_catalog()
}

/// `GET /api/db/{db}/targets/{target_id}/comet`
pub async fn get_target_comet(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db, target_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<TargetComet>>, AppError> {
    let comets = tokio::task::spawn_blocking(move || {
        let catalog = catalog(&state);
        let conn = ctx.db();
        let conn = conn.lock().map_err(AppError::db)?;
        target_comet(&conn, catalog.as_deref().map_err(String::as_str), target_id)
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
pub async fn set_target_comet(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db, target_id)): Path<(String, i32)>,
    Json(mark): Json<CometMark>,
) -> Result<Json<ApiResponse<TargetComet>>, AppError> {
    let comets = tokio::task::spawn_blocking(move || {
        let catalog = catalog(&state);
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
                    crate::comet::find(catalog, name)
                        .map_err(AppError::BadRequest)?
                        .name
                        .clone(),
                )
            }
        };
        let conn = ctx.db();
        let conn = conn.lock().map_err(AppError::db)?;
        store_mark(&conn, target_id, comet.as_deref())?;
        target_comet(
            &conn,
            catalog.as_deref().map_err(String::as_str),
            target_id,
        )
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(comets)))
}

/// `DELETE /api/db/{db}/targets/{target_id}/comet`: remove the mark, so the
/// target's name decides again.
pub async fn forget_target_comet(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db, target_id)): Path<(String, i32)>,
) -> Result<Json<ApiResponse<TargetComet>>, AppError> {
    let comets = tokio::task::spawn_blocking(move || {
        let catalog = catalog(&state);
        let conn = ctx.db();
        let conn = conn.lock().map_err(AppError::db)?;
        forget_mark(&conn, target_id)?;
        target_comet(&conn, catalog.as_deref().map_err(String::as_str), target_id)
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

/// One comet a search found.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct CometMatch {
    pub name: String,
    /// Where the comet is at the asked time, seen from Earth's centre, in
    /// ICRS degrees. Absent when its orbit cannot be propagated then.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ra_degrees: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dec_degrees: Option<f64>,
    /// The brightness the catalog's magnitude model predicts then.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub magnitude: Option<f64>,
}

/// `GET /api/comets?q=`: comets whose names contain `q`, with where each is
/// and how bright the catalog predicts it.
/// The comets whose name or designation matches `query`, with where each
/// is at Unix time `at_seconds`: the exact name first, then the brightest,
/// since "lemmon" names dozens of faint periodic comets beside the one
/// people photograph.
pub(crate) fn find_comets(
    catalog: &seiza::minor_bodies::MinorBodyCatalog,
    query: &str,
    at_seconds: f64,
    limit: usize,
) -> Vec<CometMatch> {
    let mut found = crate::comet::search(catalog, query, usize::MAX)
        .into_iter()
        .map(|body| {
            let place = crate::comet::position_at(body, at_seconds);
            CometMatch {
                name: body.name.clone(),
                ra_degrees: place.map(|place| place.0),
                dec_degrees: place.map(|place| place.1),
                magnitude: place.map(|place| place.2).filter(|mag| mag.is_finite()),
            }
        })
        .collect::<Vec<_>>();
    found.sort_by(|a, b| {
        let exact = |found: &CometMatch| !crate::comet::is_exactly(&found.name, query);
        exact(a).cmp(&exact(b)).then_with(|| {
            a.magnitude
                .unwrap_or(f64::INFINITY)
                .total_cmp(&b.magnitude.unwrap_or(f64::INFINITY))
        })
    });
    found.truncate(limit);
    found
}

pub async fn search_comets(
    State(state): State<Arc<AppState>>,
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
        let catalog = catalog(&state).map_err(|error| {
            AppError::NotFoundMessage(format!(
                "Comet search needs the Seiza minor-body catalog on this server: {error}"
            ))
        })?;
        let found = find_comets(&catalog, &search.q, at_seconds, crate::comet::SEARCH_LIMIT);
        Ok::<_, AppError>(found)
    })
    .await
    .map_err(|error| AppError::InternalError(error.to_string()))??;
    Ok(Json(ApiResponse::success(found)))
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let comet = target_comet(&conn, Ok(&catalog), 1).unwrap();
        assert_eq!(comet.comet.as_deref(), Some("C/2025 A6 (Lemmon)"));
        assert_eq!(comet.source, Some(CometSource::Name));

        store_mark(&conn, 1, None).unwrap();
        let comet = target_comet(&conn, Ok(&catalog), 1).unwrap();
        assert_eq!(comet.comet, None);
        assert_eq!(comet.source, Some(CometSource::NotAComet));
        assert_eq!(comet.named_comet.as_deref(), Some("C/2025 A6 (Lemmon)"));

        forget_mark(&conn, 1).unwrap();
        assert_eq!(
            target_comet(&conn, Ok(&catalog), 1).unwrap().source,
            Some(CometSource::Name)
        );
    }

    #[test]
    fn a_mark_makes_any_target_a_comet_and_is_kept_by_guid_or_id() {
        let conn = fixture();
        let catalog = catalog();
        assert_eq!(target_comet(&conn, Ok(&catalog), 2).unwrap().source, None);
        store_mark(&conn, 2, Some("C/2025 A6 (Lemmon)")).unwrap();
        store_mark(&conn, 3, Some("C/2025 A6 (Lemmon)")).unwrap();
        let keys: Vec<String> = conn
            .prepare("SELECT target_key FROM psf_guard_comet_target ORDER BY target_key")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(keys, ["guid:bbb-2", "id:3"]);
        let comet = target_comet(&conn, Ok(&catalog), 2).unwrap();
        assert_eq!(comet.comet.as_deref(), Some("C/2025 A6 (Lemmon)"));
        assert_eq!(comet.source, Some(CometSource::Chosen));
        assert_eq!(comet.named_comet, None);
    }

    #[test]
    fn without_the_catalog_a_mark_still_reads_and_the_reason_is_given() {
        let conn = fixture();
        store_mark(&conn, 2, Some("C/2025 A6 (Lemmon)")).unwrap();
        let comet = target_comet(&conn, Err("not installed"), 2).unwrap();
        assert_eq!(comet.comet.as_deref(), Some("C/2025 A6 (Lemmon)"));
        assert_eq!(comet.catalog_error.as_deref(), Some("not installed"));
        assert_eq!(
            target_comet(&conn, Err("not installed"), 1).unwrap().source,
            None
        );
        assert!(matches!(
            target_comet(&conn, Ok(&catalog()), 99),
            Err(AppError::NotFound)
        ));
    }
}
