//! The calibration catalog's server work: the health of each project's
//! calibration ([`health`]), grading the library's frames ([`quality`]),
//! the sessions, masters and flat groups each project's lights use
//! ([`scope`]), flat groups and their measurement ([`flat_groups`],
//! [`flat_measure`], [`flat_group_use`], [`flat_choices`]), the library
//! browser and its frame routes ([`browser`], [`library`]), duplicate
//! frames ([`duplicates`]), the sites of frames imported before the catalog
//! kept one ([`frame_sites`]) and the calibration settings ([`settings`]). The
//! server supplies what the work needs through [`host::CalibrationHost`].

pub mod browser;
pub mod duplicates;
pub mod flat_choices;
pub mod flat_group_use;
pub mod flat_groups;
pub mod flat_measure;
pub mod frame_sites;
pub mod health;
pub mod host;
pub mod library;
pub mod preview;
pub mod quality;
pub mod scope;
pub mod settings;

#[cfg(any(test, feature = "test-support"))]
pub mod test_host;
#[cfg(any(test, feature = "test-support"))]
pub mod test_library;

/// The catalog's project names by id; none when it has no project table.
pub fn project_names(
    conn: &rusqlite::Connection,
) -> std::collections::HashMap<psf_stacking::ids::ProjectId, String> {
    conn.prepare("SELECT Id, name FROM project")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<std::collections::HashMap<psf_stacking::ids::ProjectId, String>>>()
        })
        .unwrap_or_default()
}
