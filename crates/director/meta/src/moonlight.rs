//! How each rig's narrowband filters respond to moonlight, as last measured
//! from its frames. The rig's program reads it here, so issuing a program
//! never waits for a measurement and a restart does not lose one.

use super::*;
use psf_guard_director_core::moon::light::MoonlightResponse;

/// Most filters one rig's measurement may hold.
const MAX_FILTERS: usize = 256;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilterResponse {
    /// The filter as the rig's frames name it.
    pub filter_name: String,
    pub response: MoonlightResponse,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RigMoonlight {
    pub measured_at_ms: u64,
    /// Only filters with a value: measured, or estimated from another.
    pub filters: Vec<FilterResponse>,
}

impl RigMoonlight {
    /// The response of the filter called `name`, however it is capitalized.
    pub fn response(&self, name: &str) -> Option<MoonlightResponse> {
        self.filters
            .iter()
            .find(|filter| filter.filter_name.trim().eq_ignore_ascii_case(name.trim()))
            .map(|filter| filter.response)
    }

    fn validate(&self) -> Result<(), Error> {
        if self.filters.len() > MAX_FILTERS
            || self.filters.iter().any(|filter| {
                filter.filter_name.is_empty()
                    || filter.filter_name.len() > 1024
                    || !filter.response.is_valid()
            })
        {
            return Err(Error::InvalidInput);
        }
        Ok(())
    }
}

pub(crate) fn create_table(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS rig_moonlight(
            rig_id TEXT PRIMARY KEY NOT NULL REFERENCES rig(id),
            payload TEXT NOT NULL,
            measured_at_ms INTEGER NOT NULL);",
    )?;
    Ok(())
}

pub(crate) fn validate_table(conn: &Connection) -> Result<(), Error> {
    conn.prepare("SELECT rig_id,payload,measured_at_ms FROM rig_moonlight LIMIT 0")
        .map_err(|_| Error::CorruptDatabase)?;
    Ok(())
}

impl MetaStore {
    /// Save the rig's measurement in place of the one before.
    pub fn save_rig_moonlight(&mut self, rig: Uuid, measured: &RigMoonlight) -> Result<(), Error> {
        valid_id(rig)?;
        measured.validate()?;
        let payload = serde_json::to_string(measured).map_err(|_| Error::InvalidInput)?;
        let at = i64::try_from(measured.measured_at_ms).map_err(|_| Error::InvalidInput)?;
        self.connection.execute(
            "INSERT INTO rig_moonlight(rig_id,payload,measured_at_ms) VALUES(?1,?2,?3)
             ON CONFLICT(rig_id) DO UPDATE SET payload=excluded.payload,measured_at_ms=excluded.measured_at_ms",
            params![rig.to_string(), payload, at],
        )?;
        Ok(())
    }

    pub fn rig_moonlight(&self, rig: Uuid) -> Result<Option<RigMoonlight>, Error> {
        valid_id(rig)?;
        let payload: Option<String> = self
            .connection
            .query_row(
                "SELECT payload FROM rig_moonlight WHERE rig_id=?1",
                [rig.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        payload
            .map(|payload| {
                let measured: RigMoonlight =
                    serde_json::from_str(&payload).map_err(|_| Error::CorruptDatabase)?;
                measured.validate().map_err(|_| Error::CorruptDatabase)?;
                Ok(measured)
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn a_measurement_survives_the_upgrade_and_a_restart() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("meta.sqlite");
        let rig = Uuid::new_v4();
        MetaStore::create(&path)
            .unwrap()
            .create_rig(rig, "Rig")
            .unwrap();
        // A store written before measurements were kept.
        Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE rig_moonlight; PRAGMA user_version=40;")
            .unwrap();
        let mut store = MetaStore::open(&path).unwrap();
        assert_eq!(store.rig_moonlight(rig).unwrap(), None);
        let measured = RigMoonlight {
            measured_at_ms: 7,
            filters: vec![FilterResponse {
                filter_name: "Ha".into(),
                response: MoonlightResponse {
                    moonlight: 0.4,
                    sky: 0.9,
                },
            }],
        };
        store.save_rig_moonlight(rig, &measured).unwrap();
        drop(store);
        let stored = MetaStore::open(&path).unwrap().rig_moonlight(rig).unwrap();
        assert_eq!(stored.as_ref(), Some(&measured));
        let stored = stored.unwrap();
        assert!(stored.response(" HA ").is_some());
        assert!(stored.response("OIII").is_none());
    }
}
