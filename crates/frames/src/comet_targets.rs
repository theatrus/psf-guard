//! Which catalog targets are comets: a person's marks, stored as PSF
//! Guard's own rows in the catalog and keyed by the target's GUID where it
//! has one, and comets found by name in Seiza's minor-body catalog.

use psf_guard_api::error::AppError;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

pub const TABLE: &str = "psf_guard_comet_target";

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
pub fn target_key(conn: &Connection, target_id: i32) -> Result<String, AppError> {
    let has_guid = psf_stacking::ts_schema::has_column(conn, "target", "guid");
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

pub fn table_exists(conn: &Connection) -> Result<bool, AppError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [TABLE],
        |row| row.get(0),
    )
    .map_err(AppError::db)
}

/// The mark stored for a target: `Some(Some(name))` for a comet,
/// `Some(None)` for "not a comet", `None` for no mark.
pub fn stored_mark(conn: &Connection, target_id: i32) -> Result<Option<Option<String>>, AppError> {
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

pub fn target_name(conn: &Connection, target_id: i32) -> Result<String, AppError> {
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
        .and_then(|catalog| psf_stacking::comet::named_by(catalog, &name))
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
pub fn store_mark(conn: &Connection, target_id: i32, comet: Option<&str>) -> Result<(), AppError> {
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
pub fn forget_mark(conn: &Connection, target_id: i32) -> Result<(), AppError> {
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

/// The comets whose name or designation matches `query`, with where each
/// is at Unix time `at_seconds`: the exact name first, then the brightest,
/// since a discoverer's name can match dozens of faint periodic comets
/// beside the one people photograph.
pub fn find_comets(
    catalog: &seiza::minor_bodies::MinorBodyCatalog,
    query: &str,
    at_seconds: f64,
    limit: usize,
) -> Vec<CometMatch> {
    let mut found = psf_stacking::comet::search(catalog, query, usize::MAX)
        .into_iter()
        .map(|body| {
            let place = psf_stacking::comet::position_at(body, at_seconds);
            CometMatch {
                name: body.name.clone(),
                ra_degrees: place.map(|place| place.0),
                dec_degrees: place.map(|place| place.1),
                magnitude: place.map(|place| place.2).filter(|mag| mag.is_finite()),
            }
        })
        .collect::<Vec<_>>();
    found.sort_by(|a, b| {
        let exact = |found: &CometMatch| !psf_stacking::comet::is_exactly(&found.name, query);
        exact(a).cmp(&exact(b)).then_with(|| {
            a.magnitude
                .unwrap_or(f64::INFINITY)
                .total_cmp(&b.magnitude.unwrap_or(f64::INFINITY))
        })
    });
    found.truncate(limit);
    found
}
