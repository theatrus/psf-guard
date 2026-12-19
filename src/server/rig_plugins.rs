//! The N.I.N.A. plugins that serve a database: what the server knows of a
//! rig's Sync plugin ([`psf_guard_frames::sync_plugin`], re-exported here), and how a
//! catalog export treats rows on PSF Guard's waiting profile for a plugin
//! that cannot place them.
//!
//! The Sync and Director plugins keep separate protocols and credentials.
//! The export path, activation and Settings read the Sync plugin's rules
//! from here.

use axum::http::HeaderMap;
use std::collections::BTreeMap;

use crate::server::remote_sync::{
    seal, BundleTable, CatalogBundle, SyncOperation, WireValue, WireValueKind,
};

use psf_guard_frames::sync_plugin::*;

/// How an export treats rows on PSF Guard's waiting profile for the plugin
/// asking: `None` when they go out as they are, else the profile to give
/// them. A plugin that cannot place waiting rows gets them under a real
/// profile: the one it reported, else the catalog's only one.
pub(crate) struct WaitingRows {
    reported: Option<String>,
    plugin_version: String,
}

impl WaitingRows {
    pub(crate) fn for_export(
        headers: &HeaderMap,
        operation: SyncOperation,
        catalog_id: &str,
    ) -> Option<Self> {
        (operation != SyncOperation::PushGrades
            && !plugin_supports(headers, PLUGIN_WAITING_PROFILE_CAPABILITY))
        .then(|| Self {
            reported: reported_profile(catalog_id),
            plugin_version: plugin_version(headers).unwrap_or("not sent").to_owned(),
        })
    }

    /// Rewrite the bundle's waiting rows, and log what that did.
    pub(crate) fn place(&self, bundle: &mut CatalogBundle, catalog_id: &str) -> anyhow::Result<()> {
        let plugin_version = &self.plugin_version;
        match place_waiting_rows(bundle, self.reported.as_deref())? {
            Placement::Placed(profile) => tracing::info!(
                catalog = %catalog_id, %profile, %plugin_version,
                "Gave waiting rows a N.I.N.A. profile for a Sync plugin that cannot place them"
            ),
            Placement::Unknown => tracing::warn!(
                catalog = %catalog_id, %plugin_version,
                "Rows wait for a N.I.N.A. profile, and this Sync plugin cannot place them; \
                 N.I.N.A. hides them until the plugin is updated"
            ),
            Placement::NothingWaiting => {}
        }
        Ok(())
    }
}

/// What [`place_waiting_rows`] did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Placement {
    NothingWaiting,
    /// The waiting rows now carry this profile.
    Placed(String),
    /// No profile is known, so the rows stay on the waiting profile.
    Unknown,
}

/// Give rows on PSF Guard's waiting profile a real N.I.N.A. profile, for a
/// plugin that copies `profileId` as sent: `reported`, the profile the
/// plugin last reported, else the bundle's only other profile. Keeps the
/// bundle's spelling of that profile, and seals the bundle again.
pub(crate) fn place_waiting_rows(
    bundle: &mut CatalogBundle,
    reported: Option<&str>,
) -> anyhow::Result<Placement> {
    use psf_guard_director_meta::SYNC_PLACED_PROFILE;
    let profile_column = |table: &BundleTable| {
        table
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case("profileId"))
    };
    let waiting = |value: &WireValue| {
        value
            .value
            .as_deref()
            .is_some_and(|value| value.trim().eq_ignore_ascii_case(SYNC_PLACED_PROFILE))
    };
    let mut any_waiting = false;
    let mut others: BTreeMap<String, String> = BTreeMap::new();
    for table in bundle.tables.values() {
        let Some(column) = profile_column(table) else {
            continue;
        };
        for row in &table.rows {
            let value = &row.values[column];
            if waiting(value) {
                any_waiting = true;
            } else if let Some(profile) = value
                .value
                .as_deref()
                .map(str::trim)
                .filter(|profile| !profile.is_empty())
            {
                others
                    .entry(profile.to_lowercase())
                    .or_insert_with(|| profile.to_owned());
            }
        }
    }
    if !any_waiting {
        return Ok(Placement::NothingWaiting);
    }
    let profile = match reported {
        Some(reported) => Some(
            others
                .get(&reported.to_lowercase())
                .cloned()
                .unwrap_or_else(|| reported.to_owned()),
        ),
        None if others.len() == 1 => others.into_values().next(),
        None => None,
    };
    let Some(profile) = profile else {
        return Ok(Placement::Unknown);
    };
    for table in bundle.tables.values_mut() {
        let Some(column) = profile_column(table) else {
            continue;
        };
        for row in &mut table.rows {
            if waiting(&row.values[column]) {
                row.values[column] = WireValue {
                    kind: WireValueKind::Text,
                    value: Some(profile.clone()),
                };
            }
        }
    }
    seal(bundle)?;
    Ok(Placement::Placed(profile))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::remote_sync::{
        digest_hex, BundleColumn, BundleRow, CatalogIdentity, PROTOCOL_VERSION,
    };

    fn waiting_bundle(profiles: &[&str]) -> CatalogBundle {
        let column = |name: &str| BundleColumn {
            name: name.into(),
            declared_type: "TEXT".into(),
            not_null: false,
            primary_key: false,
        };
        let text = |value: &str| WireValue {
            kind: WireValueKind::Text,
            value: Some(value.into()),
        };
        let table = BundleTable {
            columns: vec![column("Id"), column("profileId")],
            rows: profiles
                .iter()
                .enumerate()
                .map(|(id, profile)| BundleRow {
                    values: vec![text(&id.to_string()), text(profile)],
                })
                .collect(),
        };
        CatalogBundle {
            protocol_version: PROTOCOL_VERSION,
            bundle_id: "bundle".into(),
            created_at_utc: "2026-11-07T00:00:00Z".into(),
            operation: SyncOperation::PushPlanning,
            source: CatalogIdentity {
                id: "rig".into(),
                product: "PSF Guard".into(),
                product_version: "test".into(),
                schema_version: 23,
            },
            tables: [
                ("project".to_string(), table.clone()),
                ("exposuretemplate".to_string(), table),
            ]
            .into(),
            payload_sha256: Some("stale".into()),
        }
    }

    fn profiles_in(bundle: &CatalogBundle) -> Vec<String> {
        bundle.tables["project"]
            .rows
            .iter()
            .map(|row| row.values[1].value.clone().unwrap())
            .collect()
    }

    #[test]
    fn waiting_rows_get_the_reported_profile_in_the_bundles_spelling() {
        const WAITING: &str = psf_guard_director_meta::SYNC_PLACED_PROFILE;
        let reducer = "9F1C0D2E-0000-4000-8000-00000000000A";
        let mut bundle = waiting_bundle(&[reducer, "profile-b", WAITING]);

        let placed = place_waiting_rows(&mut bundle, Some(&reducer.to_lowercase())).unwrap();

        assert_eq!(placed, Placement::Placed(reducer.into()));
        assert_eq!(profiles_in(&bundle), [reducer, "profile-b", reducer]);
        assert!(bundle.tables["exposuretemplate"]
            .rows
            .iter()
            .all(|row| row.values[1].value.as_deref() != Some(WAITING)));
        // Sealed again over the changed rows.
        let mut unsealed = bundle.clone();
        unsealed.payload_sha256 = None;
        assert_eq!(
            bundle.payload_sha256,
            Some(digest_hex(&serde_json::to_vec(&unsealed).unwrap()))
        );
    }

    #[test]
    fn waiting_rows_fall_back_to_the_only_profile_and_stay_when_none_is_known() {
        const WAITING: &str = psf_guard_director_meta::SYNC_PLACED_PROFILE;
        // A reported profile the bundle does not use is still the plugin's.
        let mut blank = waiting_bundle(&[WAITING]);
        assert_eq!(
            place_waiting_rows(&mut blank, Some("profile-new")).unwrap(),
            Placement::Placed("profile-new".into())
        );

        let mut single = waiting_bundle(&["profile-a", "PROFILE-A", WAITING]);
        assert_eq!(
            place_waiting_rows(&mut single, None).unwrap(),
            Placement::Placed("profile-a".into())
        );

        let mut two = waiting_bundle(&["profile-a", "profile-b", WAITING]);
        assert_eq!(
            place_waiting_rows(&mut two, None).unwrap(),
            Placement::Unknown
        );
        assert_eq!(profiles_in(&two)[2], WAITING);
        assert_eq!(two.payload_sha256.as_deref(), Some("stale"));

        let mut none = waiting_bundle(&["profile-a"]);
        assert_eq!(
            place_waiting_rows(&mut none, Some("profile-b")).unwrap(),
            Placement::NothingWaiting
        );
        assert_eq!(profiles_in(&none), ["profile-a"]);
    }
}
