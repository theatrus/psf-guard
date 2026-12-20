//! What PSF Guard knows of a rig's Sync plugin from its requests: the
//! headers it sends, what it supports, the N.I.N.A. profile it last
//! reported, and when each paired client last called.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::http::HeaderMap;
use psf_stacking::ids::DatabaseId;
use serde::{Deserialize, Serialize};

/// The Sync plugin's release version, sent with every request. The server
/// logs it; behavior follows [`PLUGIN_CAPABILITIES_HEADER`], not the
/// version, since a local build reports `0.1.0.0`.
pub const PLUGIN_VERSION_HEADER: &str = "x-psf-guard-plugin-version";
/// What the Sync plugin supports, comma-separated, sent with every request.
/// A request without it comes from a plugin older than the header.
pub const PLUGIN_CAPABILITIES_HEADER: &str = "x-psf-guard-plugin-capabilities";
/// A plugin capability: the plugin writes rows on PSF Guard's waiting
/// profile ([`psf_guard_director_meta::SYNC_PLACED_PROFILE`]) into the
/// N.I.N.A. profile it runs in. An older plugin copies the ID as sent, and
/// N.I.N.A. then hides the rows, so the server gives them a real profile
/// first (see `place_waiting_rows` in the server's `rig_plugins`).
pub const PLUGIN_WAITING_PROFILE_CAPABILITY: &str = "waiting_profile_v1";

/// Whether the requesting plugin lists `capability` in
/// [`PLUGIN_CAPABILITIES_HEADER`].
pub fn plugin_supports(headers: &HeaderMap, capability: &str) -> bool {
    headers
        .get_all(PLUGIN_CAPABILITIES_HEADER)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|listed| listed.trim().eq_ignore_ascii_case(capability))
}

/// The N.I.N.A. profile a plugin paired with `catalog_id` last reported,
/// from its star-detection settings.
pub fn reported_profile(catalog_id: &DatabaseId) -> Option<String> {
    psf_guard_quality::star_detection::current()
        .plugin_profile(catalog_id.as_str())
        .map(str::to_owned)
}

/// The version a request's [`PLUGIN_VERSION_HEADER`] reports.
pub fn plugin_version(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(PLUGIN_VERSION_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|version| !version.is_empty())
}

/// Every capability a request lists in [`PLUGIN_CAPABILITIES_HEADER`],
/// lower case, sorted, once each.
pub fn plugin_capabilities(headers: &HeaderMap) -> Vec<String> {
    let mut listed: Vec<String> = headers
        .get_all(PLUGIN_CAPABILITIES_HEADER)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|listed| listed.trim().to_ascii_lowercase())
        .filter(|listed| !listed.is_empty())
        .collect();
    listed.sort();
    listed.dedup();
    listed
}

/// A client's last authenticated Sync request.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SyncContact {
    /// Unix seconds.
    pub at: i64,
    /// What [`PLUGIN_VERSION_HEADER`] reported; `None` when it was not sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// What [`PLUGIN_CAPABILITIES_HEADER`] listed.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

impl SyncContact {
    /// The client writes rows on the waiting profile into its own N.I.N.A.
    /// profile, so new projects need no placing on the server.
    pub fn places_new_projects(&self) -> bool {
        self.capabilities
            .iter()
            .any(|listed| listed == PLUGIN_WAITING_PROFILE_CAPABILITY)
    }
}

/// Catalog ID, then credential holder (a client ID or
/// [`psf_guard_core::db_registry::LEGACY_KEY_HOLDER`]), to its last contact.
type Contacts = BTreeMap<DatabaseId, BTreeMap<String, SyncContact>>;

/// Rewrite the file at most this often when only the time changed.
const CONTACT_WRITE_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// When each paired client last called, with the version and capabilities
/// it reported. Kept in memory and in a small file below the cache folder,
/// so Settings can show it after a restart. Losing the file loses only this
/// history.
pub struct SyncContacts {
    /// `None` keeps the contacts in memory only.
    path: Option<PathBuf>,
    state: Mutex<ContactState>,
    /// Serializes file writes, and records the generation last written so an
    /// older snapshot never replaces a newer one.
    written: Arc<Mutex<u64>>,
}

#[derive(Default)]
struct ContactState {
    contacts: Contacts,
    /// Bumped for each snapshot sent to the file.
    generation: u64,
    last_write: Option<Instant>,
}

impl SyncContacts {
    pub fn path_in(cache_root: impl AsRef<Path>) -> PathBuf {
        cache_root.as_ref().join("sync-plugin-contacts.json")
    }

    pub fn new(cache_root: impl AsRef<Path>) -> Self {
        let path = Self::path_in(cache_root);
        let contacts = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path: Some(path),
            state: Mutex::new(ContactState {
                contacts,
                ..ContactState::default()
            }),
            written: Arc::default(),
        }
    }

    /// Contacts that are never written to disk.
    pub fn in_memory() -> Self {
        Self {
            path: None,
            state: Mutex::default(),
            written: Arc::default(),
        }
    }

    /// Record an authenticated request from `holder` to `catalog_id`.
    /// `current(catalog, holder)` returns whether a recorded credential still
    /// exists; the others are dropped when the file is next written. The
    /// file is written off the request path.
    pub fn note(
        &self,
        catalog_id: &DatabaseId,
        holder: &str,
        headers: &HeaderMap,
        current: impl Fn(&DatabaseId, &str) -> bool,
    ) {
        let contact = SyncContact {
            at: chrono::Utc::now().timestamp(),
            version: plugin_version(headers).map(str::to_owned),
            capabilities: plugin_capabilities(headers),
        };
        let snapshot = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let previous = state
                .contacts
                .entry(catalog_id.to_owned())
                .or_default()
                .insert(holder.to_owned(), contact.clone());
            let changed = previous.is_none_or(|previous| {
                previous.version != contact.version || previous.capabilities != contact.capabilities
            });
            if !changed
                && state
                    .last_write
                    .is_some_and(|at| at.elapsed() < CONTACT_WRITE_INTERVAL)
            {
                return;
            }
            state.last_write = Some(Instant::now());
            state.contacts.retain(|catalog, holders| {
                holders.retain(|holder, _| current(catalog, holder));
                !holders.is_empty()
            });
            state.generation += 1;
            (state.generation, state.contacts.clone())
        };
        let Some(path) = self.path.clone() else {
            return;
        };
        let written = self.written.clone();
        let write = move || {
            let (generation, contacts) = snapshot;
            let Ok(mut last) = written.lock() else {
                return;
            };
            if *last >= generation {
                return;
            }
            match write_atomically(&path, &contacts) {
                Ok(()) => *last = generation,
                Err(error) => tracing::debug!(%error, "Sync plugin contacts were not saved"),
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn_blocking(write);
            }
            Err(_) => write(),
        }
    }

    /// The last contact of each credential holder for `catalog_id`.
    pub fn for_catalog(&self, catalog_id: &DatabaseId) -> BTreeMap<String, SyncContact> {
        self.state
            .lock()
            .ok()
            .and_then(|state| state.contacts.get(catalog_id).cloned())
            .unwrap_or_default()
    }
}

fn write_atomically(path: &Path, contacts: &Contacts) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec(contacts)?)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_capabilities_are_read_from_a_comma_separated_header() {
        let mut headers = HeaderMap::new();
        assert!(!plugin_supports(
            &headers,
            PLUGIN_WAITING_PROFILE_CAPABILITY
        ));
        headers.insert(
            PLUGIN_CAPABILITIES_HEADER,
            "something_v2, Waiting_Profile_V1".parse().unwrap(),
        );
        assert!(plugin_supports(&headers, PLUGIN_WAITING_PROFILE_CAPABILITY));
        assert!(!plugin_supports(&headers, "waiting_profile_v2"));
    }

    #[test]
    fn contacts_keep_each_clients_version_and_capabilities_across_a_restart() {
        let directory = tempfile::tempdir().unwrap();
        let contacts = SyncContacts::new(directory.path());
        let mut headers = HeaderMap::new();
        headers.insert(PLUGIN_VERSION_HEADER, "1.4.0.0".parse().unwrap());
        headers.insert(
            PLUGIN_CAPABILITIES_HEADER,
            "Waiting_Profile_V1, other_v2, waiting_profile_v1"
                .parse()
                .unwrap(),
        );
        let all = |_: &DatabaseId, _: &str| true;
        contacts.note(&DatabaseId::from("rig"), "client-a", &headers, all);
        contacts.note(
            &DatabaseId::from("rig"),
            "remote-api-key",
            &HeaderMap::new(),
            all,
        );
        contacts.note(&DatabaseId::from("gone"), "client-b", &headers, all);
        // A write drops credentials and catalogs that no longer exist.
        contacts.note(
            &DatabaseId::from("rig"),
            "client-c",
            &headers,
            |catalog, holder| catalog == "rig" && holder != "client-c-revoked",
        );

        let reopened = SyncContacts::new(directory.path());
        let seen = reopened.for_catalog(&DatabaseId::from("rig"));
        assert_eq!(seen["client-a"].version.as_deref(), Some("1.4.0.0"));
        assert_eq!(
            seen["client-a"].capabilities,
            ["other_v2", "waiting_profile_v1"]
        );
        assert!(seen["client-a"].places_new_projects());
        assert_eq!(seen["remote-api-key"].version, None);
        assert!(!seen["remote-api-key"].places_new_projects());
        assert!(reopened.for_catalog(&DatabaseId::from("other")).is_empty());
        assert!(reopened.for_catalog(&DatabaseId::from("gone")).is_empty());
        assert!(seen.contains_key("client-c"));
    }
}
