//! The forecast saved for a rig's night: what the night's schedule planned,
//! by target and filter, as last computed before the night began. A night's
//! review compares it with what the rig captured. Nothing plans from it, so
//! saving one leaves [`MetaStore::planning_rows_written`] unchanged.

use super::*;
use crate::preferences::TimingValues;
use psf_guard_director_core::night::NightDate;

/// Most rows one saved forecast may hold.
pub const MAX_ROWS: usize = 2048;
/// Longest project, target or filter name a row may hold, in bytes.
const MAX_NAME_BYTES: usize = 1024;
/// Saved forecasts older than this many nights are deleted when another is
/// saved.
const KEPT_NIGHTS: i64 = 400;

/// What one target was planned to take in one filter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "PlannedFilterRow"))]
pub struct PlannedRow {
    /// The project and target, as the rig's database numbers them.
    pub project_id: i64,
    pub project_name: String,
    pub target_id: i64,
    pub target_name: String,
    pub filter: String,
    /// Exposures planned.
    pub frames: u32,
    /// Their exposure time, in seconds.
    pub exposure_seconds: f64,
}

/// A night's saved forecast.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "SavedNightForecast"))]
pub struct NightForecast {
    pub date: NightDate,
    /// When the forecast was computed.
    pub saved_at_ms: u64,
    /// The runtime the schedule followed: `director` or `target_scheduler`.
    pub runtime: String,
    /// The step times the schedule used.
    pub timing: TimingValues,
    pub rows: Vec<PlannedRow>,
}

impl NightForecast {
    fn validate(&self) -> Result<(), Error> {
        let name = |text: &str| text.len() <= MAX_NAME_BYTES;
        if self.rows.len() > MAX_ROWS
            || !matches!(self.runtime.as_str(), "director" | "target_scheduler")
            || self.rows.iter().any(|row| {
                !name(&row.project_name)
                    || !name(&row.target_name)
                    || !name(&row.filter)
                    || !row.exposure_seconds.is_finite()
                    || row.exposure_seconds < 0.0
            })
        {
            return Err(Error::InvalidInput);
        }
        Ok(())
    }
}

pub(crate) fn create_table(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS night_forecast(
            rig_id TEXT NOT NULL REFERENCES rig(id),
            night_date TEXT NOT NULL,
            payload TEXT NOT NULL,
            saved_at_ms INTEGER NOT NULL,
            PRIMARY KEY(rig_id,night_date));",
    )?;
    Ok(())
}

pub(crate) fn validate_table(conn: &Connection) -> Result<(), Error> {
    conn.prepare("SELECT rig_id,night_date,payload,saved_at_ms FROM night_forecast LIMIT 0")
        .map_err(|_| Error::CorruptDatabase)?;
    Ok(())
}

impl MetaStore {
    /// Save the rig's forecast for its night, in place of any saved before,
    /// and delete the rig's forecasts for nights more than 400 nights
    /// earlier.
    pub fn save_night_forecast(
        &mut self,
        rig: Uuid,
        forecast: &NightForecast,
    ) -> Result<(), Error> {
        valid_id(rig)?;
        forecast.validate()?;
        let payload = serde_json::to_string(forecast).map_err(|_| Error::InvalidInput)?;
        let saved_at = i64::try_from(forecast.saved_at_ms).map_err(|_| Error::InvalidInput)?;
        let date = forecast.date.to_string();
        // Nothing plans from a saved forecast.
        self.writing_liveness(|store| {
            let tx = store.connection.transaction()?;
            tx.execute(
                "INSERT INTO night_forecast(rig_id,night_date,payload,saved_at_ms) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(rig_id,night_date) DO UPDATE SET payload=excluded.payload,saved_at_ms=excluded.saved_at_ms",
                params![rig.to_string(), date, payload, saved_at],
            )?;
            tx.execute(
                "DELETE FROM night_forecast WHERE rig_id=?1 AND night_date<date(?2,?3)",
                params![rig.to_string(), date, format!("-{KEPT_NIGHTS} days")],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    /// The rig's saved forecast for its night, if one was saved.
    pub fn night_forecast(
        &self,
        rig: Uuid,
        date: NightDate,
    ) -> Result<Option<NightForecast>, Error> {
        valid_id(rig)?;
        let payload: Option<String> = self
            .connection
            .query_row(
                "SELECT payload FROM night_forecast WHERE rig_id=?1 AND night_date=?2",
                params![rig.to_string(), date.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        payload
            .map(|payload| {
                let forecast: NightForecast =
                    serde_json::from_str(&payload).map_err(|_| Error::CorruptDatabase)?;
                if forecast.date != date {
                    return Err(Error::CorruptDatabase);
                }
                Ok(forecast)
            })
            .transpose()
    }
}
