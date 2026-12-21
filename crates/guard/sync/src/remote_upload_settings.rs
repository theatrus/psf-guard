//! A database's remote upload settings, as Settings reads and changes them:
//! who may send, where received images go, and matching the folder layout to
//! the catalog's own folders.

use psf_guard_api::error::AppError;
use psf_guard_core::db_registry::{
    DbEntry, RemoteClientKind, RemoteImageUploadConfig, RemoteImageUploadDirectoryLayout,
    RemoteImageUploadPlacement, RemoteImageUploadTemplateSource,
    DEFAULT_REMOTE_UPLOAD_DIRECTORY_TEMPLATE, LEGACY_KEY_HOLDER,
};
use psf_stacking::ids::DatabaseId;
use serde::{Deserialize, Serialize};

use crate::remote_upload_layout::{detect_catalog_directory_layout, DetectedDirectoryLayout};
use crate::sync_plugin::{SyncContact, SyncContacts};

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct RemoteImageUploadSummary {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub image_directory: Option<String>,
    pub placement: RemoteImageUploadPlacement,
    /// Operator-selected fallback below the receive directory.
    pub directory_template: String,
    /// Effective catalog-derived template, when detection found one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub catalog_directory_template: Option<String>,
    pub directory_template_source: RemoteImageUploadTemplateSource,
    pub directory_template_samples: usize,
    pub token_configured: bool,
    /// The single remote API key is set, apart from any paired client.
    pub key_configured: bool,
    /// Paired Sync plugins may sync.
    pub sync_enabled: bool,
    /// Paired PSF Guard servers, and clients using the remote API key, may
    /// sync.
    pub peer_sync_enabled: bool,
    /// Paired clients, for the Settings lists and per-client revocation.
    #[serde(default)]
    pub clients: Vec<RemoteClientSummary>,
    /// The last request made with the remote API key, which belongs to no
    /// paired client.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub key_contact: Option<SyncContactSummary>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct RemoteClientSummary {
    pub client_uuid: String,
    pub name: String,
    pub paired_at: i64,
    /// `plugin` for the N.I.N.A. Sync plugin, `peer` for another PSF Guard.
    pub kind: RemoteClientKind,
    /// The client's last Sync request since contacts were first recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_contact: Option<SyncContactSummary>,
}

/// A client's last Sync request, as Settings shows it.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct SyncContactSummary {
    /// Unix seconds.
    pub at: i64,
    /// The plugin version it reported; `None` when it sent none: a Sync
    /// plugin older than the version header, or another PSF Guard.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    pub capabilities: Vec<String>,
    /// The client writes new projects into its own N.I.N.A. profile.
    /// Otherwise the server places them before sending.
    pub places_new_projects: bool,
}

impl From<SyncContact> for SyncContactSummary {
    fn from(contact: SyncContact) -> Self {
        Self {
            places_new_projects: contact.places_new_projects(),
            at: contact.at,
            version: contact.version,
            capabilities: contact.capabilities,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteImageUploadUpdate {
    pub enabled: bool,
    #[serde(default)]
    pub image_directory: Option<String>,
    /// Plaintext is accepted only by this management-gated settings route and
    /// is immediately replaced by its salted SHA-256 digest in the registry.
    #[serde(default)]
    pub token: Option<String>,
    /// Opt this database into the remote scheduler sync protocol. Separate
    /// from `enabled` so a key can grant image upload without granting sync,
    /// or the reverse. Absent means "leave the stored setting alone".
    #[serde(default)]
    pub sync_enabled: Option<bool>,
    /// The same grant for paired PSF Guard servers and the remote API key.
    /// Absent means "leave the stored setting alone".
    #[serde(default)]
    pub peer_sync_enabled: Option<bool>,
    /// Remove the single remote API key. Paired clients keep working.
    /// Ignored when `token` sets a new key in the same request.
    #[serde(default)]
    pub clear_token: bool,
    /// Optional so older management clients leave the stored layout alone.
    #[serde(default)]
    pub placement: Option<RemoteImageUploadPlacement>,
    /// The layout to use. Ignored when `directory_template_source` is
    /// `catalog`: the catalog match stays and the stored fallback is left
    /// alone.
    #[serde(default)]
    pub directory_template: Option<String>,
    /// `preset` says the person chose `directory_template` as the layout:
    /// when it changes what is in force it replaces a catalog match, and a
    /// scan in the same save cannot override it (an explicit
    /// `rescan_directory_layout` can, being the later wish). `catalog` says
    /// the catalog match stays and the template, if any, is ignored. Omitted
    /// (older clients) keeps the pre-0.9.3 reading: the template counts as a
    /// choice only when it differs from the stored fallback, so a client
    /// echoing the fallback changes nothing, and on the save that first
    /// selects the catalog tree the first detection still decides.
    #[serde(default)]
    pub directory_template_source: Option<RemoteImageUploadTemplateSource>,
    /// Request a fresh catalog/tree match even when the layout settings did
    /// not otherwise change.
    #[serde(default)]
    pub rescan_directory_layout: bool,
}

/// A database's receiver settings, its paired clients and their last
/// contacts, as Settings shows them.
pub fn remote_image_upload_summary(
    id: &DatabaseId,
    config: Option<&RemoteImageUploadConfig>,
    contacts: &SyncContacts,
) -> RemoteImageUploadSummary {
    let mut contacts = contacts.for_catalog(id);
    let directory_layout = config.and_then(|config| config.directory_layout.as_ref());
    RemoteImageUploadSummary {
        // As saved: a folder that is missing now refuses uploads but does
        // not turn the setting off.
        enabled: config.is_some_and(|config| config.enabled),
        image_directory: config
            .map(|config| config.image_dir.clone())
            .filter(|directory| !directory.is_empty()),
        placement: config.map(|config| config.placement).unwrap_or_default(),
        directory_template: config
            .map(|config| config.fallback_directory_template().to_string())
            .unwrap_or_else(|| DEFAULT_REMOTE_UPLOAD_DIRECTORY_TEMPLATE.to_string()),
        catalog_directory_template: directory_layout
            .filter(|layout| layout.source == RemoteImageUploadTemplateSource::Catalog)
            .map(|layout| layout.template.clone()),
        directory_template_source: directory_layout
            .map(|layout| layout.source)
            .unwrap_or_default(),
        directory_template_samples: directory_layout.map(|layout| layout.samples).unwrap_or(0),
        token_configured: config.is_some_and(|config| config.token_is_configured()),
        key_configured: config.is_some_and(|config| config.legacy_key_configured()),
        sync_enabled: config.is_some_and(|config| config.sync_enabled),
        peer_sync_enabled: config.is_some_and(|config| config.peer_sync_allowed()),
        clients: config
            .map(|config| {
                config
                    .clients
                    .iter()
                    .map(|client| RemoteClientSummary {
                        client_uuid: client.client_uuid.clone(),
                        name: client.name.clone(),
                        paired_at: client.paired_at,
                        kind: client.kind,
                        last_contact: contacts.remove(&client.client_uuid).map(Into::into),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        key_contact: config
            .filter(|config| config.legacy_key_configured())
            .and_then(|_| contacts.remove(LEGACY_KEY_HOLDER))
            .map(Into::into),
    }
}

/// Apply a management client's receiver settings. Returns whether the
/// request chose a folder layout, which a catalog scan in the same save must
/// not override.
pub fn apply_remote_image_upload_update(
    entry: &mut DbEntry,
    update: &RemoteImageUploadUpdate,
) -> Result<bool, AppError> {
    let mut config = entry.remote_image_upload.clone().unwrap_or_default();
    let was_receiving = config.enabled;
    let was_syncing = config.sync_enabled;
    let peers_were_syncing = config.peer_sync_allowed();
    let previous_dir = config.image_dir.clone();
    config.enabled = update.enabled;
    if let Some(directory) = update.image_directory.as_ref() {
        config.image_dir = directory.trim().to_string();
    }
    if let Some(token) = update.token.as_ref() {
        config
            .set_token(token)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
    } else if update.clear_token {
        config.clear_token();
    }
    // Each grant changes alone: the peers' grant stops following the
    // plugins' the first time either is set.
    if update.sync_enabled.is_some() || update.peer_sync_enabled.is_some() {
        config.pin_peer_sync();
    }
    if let Some(sync_enabled) = update.sync_enabled {
        config.sync_enabled = sync_enabled;
    }
    if let Some(peer_sync_enabled) = update.peer_sync_enabled {
        let has_peer_credential =
            config.legacy_key_configured() || config.has_client_of(RemoteClientKind::Peer);
        // Checked when the grant turns on. A save that leaves it on, such
        // as one that removes the key, is not refused.
        if peer_sync_enabled && !peers_were_syncing && !has_peer_credential {
            return Err(AppError::BadRequest(
                "pair a PSF Guard server or set a remote API key before turning on its sync".into(),
            ));
        }
        config.peer_sync_enabled = Some(peer_sync_enabled);
    }
    let target_tree_was_selected = update.placement.is_some_and(|placement| {
        placement == RemoteImageUploadPlacement::TargetTree
            && config.placement != RemoteImageUploadPlacement::TargetTree
    });
    if let Some(placement) = update.placement {
        config.placement = placement;
    }
    let mut layout_chosen = false;
    if let Some(template) = update
        .directory_template
        .as_deref()
        // In catalog mode a template, if a client sends one anyway, is not
        // used for anything, so it is neither validated nor stored.
        .filter(|_| {
            update.directory_template_source != Some(RemoteImageUploadTemplateSource::Catalog)
        })
    {
        psf_guard_core::remote_upload_template::validate_directory_template(template)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let template = template.trim().replace('\\', "/");
        // Is this template a choice, and does it hold against a catalog scan
        // in the same save?
        //
        // A client that says `preset` chose it — when it changes what is in
        // force. The form echoes the summary's template on every save, and
        // an echo must not turn a legacy entry with no layout into an
        // explicit one (that moves where calibration frames land). A real
        // choice holds against a scan even on the save that first switches
        // to the catalog tree: the form only says `preset` for a layout the
        // person touched.
        //
        // A client that says nothing is older than the field: as before
        // 0.9.3 a template counts when it differs from the stored fallback
        // (or the tree was just selected), and on that first-tree save the
        // first detection still decides, because such a client cannot tell
        // an untouched default from a pick.
        let (chosen, holds) = match update.directory_template_source {
            Some(RemoteImageUploadTemplateSource::Preset) => {
                let changes = template != config.directory_template()
                    || config.directory_layout.is_none() && target_tree_was_selected
                    || config.directory_layout.as_ref().is_some_and(|layout| {
                        layout.source == RemoteImageUploadTemplateSource::Catalog
                    });
                (changes, true)
            }
            Some(RemoteImageUploadTemplateSource::Catalog) => (false, false),
            None => (
                target_tree_was_selected || template != config.fallback_directory_template(),
                !target_tree_was_selected,
            ),
        };
        if chosen {
            // The chosen layout is the layout: it replaces a catalog match
            // rather than hiding behind it as the fallback (#399).
            config.directory_layout = Some(RemoteImageUploadDirectoryLayout {
                template: template.clone(),
                fallback_template: template,
                source: RemoteImageUploadTemplateSource::Preset,
                samples: 0,
            });
            layout_chosen = holds;
        }
    }
    // Checked when the grant turns on. Every save from Settings sends the
    // stored value back, so a save that removes the last credential, the
    // key, must not be refused for a grant that was already on.
    if config.sync_enabled && !was_syncing && !config.token_is_configured() {
        return Err(AppError::BadRequest(
            "generate a remote API key before enabling remote scheduler sync".into(),
        ));
    }
    // The receive folder is checked when uploads turn on or the folder
    // changes. A folder missing now refuses uploads but leaves the setting
    // on, so other changes (sync off, a new key) still save meanwhile.
    if config.enabled && (!was_receiving || config.image_dir != previous_dir) {
        config
            .validated_image_dir(&entry.image_dirs)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
    }
    entry.remote_image_upload = Some(config);
    Ok(layout_chosen)
}

/// Matches the remote upload folder layout to the catalog's folders when
/// the update changed what the layout depends on, or asked for a rescan.
pub async fn scan_remote_image_layout(
    previous_entry: &DbEntry,
    updated_entry: &mut DbEntry,
    update: Option<&RemoteImageUploadUpdate>,
    layout_chosen: bool,
) -> Result<(), AppError> {
    let rescan_requested = update.is_some_and(|update| update.rescan_directory_layout);
    let remote_layout_scan = updated_entry
        .remote_image_upload
        .as_ref()
        .filter(|config| {
            config.enabled
                && config.placement == RemoteImageUploadPlacement::TargetTree
                // A scan whose result a layout chosen in this save would
                // discard is not run: it walks the receive root under the
                // registry write lock. An explicit rescan is run and wins.
                && (!layout_chosen || rescan_requested)
                && remote_image_layout_needs_scan(
                    previous_entry,
                    updated_entry,
                    update,
                )
        })
        .map(|config| {
            config
                .validated_image_dir(&updated_entry.image_dirs)
                .map(|receive_root| (updated_entry.db_path.clone(), receive_root))
                .map_err(|error| AppError::BadRequest(error.to_string()))
        })
        .transpose()?;
    let Some((database_path, receive_root)) = remote_layout_scan else {
        return Ok(());
    };
    let detected = tokio::task::spawn_blocking(move || {
        detect_catalog_directory_layout(&database_path, &receive_root)
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("remote upload layout scan failed: {error}"))
    })?;
    let detected = match detected {
        Ok(detected) => detected,
        Err(error) => {
            tracing::warn!(
                database = %updated_entry.id,
                "Could not detect remote upload catalog layout; using preset: {error:#}"
            );
            None
        }
    };
    let config = updated_entry
        .remote_image_upload
        .as_mut()
        .expect("layout scanning requires remote upload configuration");
    adopt_detected_layout(config, detected, layout_chosen && !rescan_requested);
    Ok(())
}

/// Fold a catalog scan's result into the receiver settings. A layout chosen
/// in the same request wins over whatever the scan found: the person asked
/// for that layout, and a scan that promoted the catalog match back over it
/// is exactly what #399 reported. An empty or failed scan returns a catalog
/// layout to its fallback and leaves a chosen one alone.
fn adopt_detected_layout(
    config: &mut RemoteImageUploadConfig,
    detected: Option<DetectedDirectoryLayout>,
    layout_chosen: bool,
) {
    // The caller passes `layout_chosen = false` for an explicit rescan: the
    // person asked to match the catalog again, and that is the later wish.
    if layout_chosen {
        return;
    }
    match detected {
        Some(detected) => {
            config.directory_layout = Some(RemoteImageUploadDirectoryLayout {
                template: detected.template,
                fallback_template: config.fallback_directory_template().to_string(),
                source: RemoteImageUploadTemplateSource::Catalog,
                samples: detected.samples,
            });
        }
        None => reset_catalog_directory_layout(config),
    }
}

fn remote_image_layout_needs_scan(
    previous: &DbEntry,
    updated: &DbEntry,
    request: Option<&RemoteImageUploadUpdate>,
) -> bool {
    if request.is_some_and(|request| request.rescan_directory_layout) {
        return true;
    }
    // A changed layout choice is deliberately not a trigger: choosing a
    // layout is a decision, not a reason to go looking for another. (It used
    // to be, and the scan promoted the catalog match back over the layout
    // just chosen — #399.)
    let previous_config = previous.remote_image_upload.as_ref();
    let updated_config = updated.remote_image_upload.as_ref();
    previous.db_path != updated.db_path
        || previous.image_dirs != updated.image_dirs
        || previous_config.map(|config| config.enabled)
            != updated_config.map(|config| config.enabled)
        || previous_config.map(|config| config.image_dir.trim())
            != updated_config.map(|config| config.image_dir.trim())
        || previous_config.map(|config| config.placement)
            != updated_config.map(|config| config.placement)
}

fn reset_catalog_directory_layout(config: &mut RemoteImageUploadConfig) {
    if config
        .directory_layout
        .as_ref()
        .is_some_and(|layout| layout.source == RemoteImageUploadTemplateSource::Catalog)
    {
        let fallback = config.fallback_directory_template().to_string();
        config.directory_layout = Some(RemoteImageUploadDirectoryLayout {
            template: fallback.clone(),
            fallback_template: fallback,
            source: RemoteImageUploadTemplateSource::Preset,
            samples: 0,
        });
    }
}

#[cfg(test)]
mod tests;
