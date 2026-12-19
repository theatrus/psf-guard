//! Managing remote PSF Guard peers, and syncing with one from the UI.
//!
//! `remote_sync` is the receiving half of the protocol and `sync_client` the
//! sending half; this is the surface that lets someone drive the sending half
//! from a browser instead of a terminal.
//!
//! A peer is added with a pairing code an editor generated on it: this
//! server exchanges the code for its own credential there, so the peer
//! lists this server and can remove it alone. A peer older than pairing
//! between PSF Guard servers takes its remote API key.
//!
//! The credential never reaches the browser. It is written once through the
//! CRUD route an editor uses, stored in the registry, and read back only by
//! this process when it talks to the peer. A peer is a network address, not a
//! server path, so the database-management gate does not apply.

use axum::{
    extract::{Path, State},
    Json,
};
use psf_guard_core::host::require_registry_path;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

use crate::{
    server::state::AppState,
    server::sync_client::{sync_remote, RemoteDirection, RemoteSyncOptions},
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::db_registry::{DbRegistry, PeerEntry};

/// A peer as the browser sees it: everything but the key.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct PeerSummary {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub catalog_id: Option<String>,
    pub token_configured: bool,
}

impl From<&PeerEntry> for PeerSummary {
    fn from(entry: &PeerEntry) -> Self {
        Self {
            id: entry.id.clone(),
            name: entry.name.clone(),
            base_url: entry.base_url.clone(),
            catalog_id: entry.catalog_id.clone(),
            token_configured: !entry.token.trim().is_empty(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct UpsertPeerRequest {
    pub name: String,
    pub base_url: String,
    /// Absent on an edit means "keep the stored key".
    #[serde(default)]
    pub token: Option<String>,
    /// A pairing code generated on the peer for one of its databases. This
    /// server exchanges it for its own credential and stores that; it wins
    /// over `token` and `catalog_id`.
    #[serde(default)]
    pub pairing_code: Option<String>,
    #[serde(default)]
    pub catalog_id: Option<String>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct PeerCheck {
    pub reachable: bool,
    pub product: Option<String>,
    pub product_version: Option<String>,
    pub protocol_version: Option<u32>,
    pub catalogs: Vec<String>,
    pub capabilities: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize, ts_rs::TS)]
pub struct RemoteSyncRequest {
    pub peer_id: String,
    /// `pull`, `push_planning`, or `push_grades`.
    #[ts(as = "psf_guard_sync::scheduler_sync::SchedulerSyncKind")]
    pub direction: String,
    #[serde(default = "default_true")]
    #[ts(optional, as = "Option<_>")]
    pub dry_run: bool,
    #[serde(default = "default_true")]
    #[ts(optional, as = "Option<_>")]
    pub reviewed_only: bool,
    #[serde(default = "default_true")]
    #[ts(optional, as = "Option<_>")]
    pub with_image_data: bool,
    /// For a pull that writes: the project and exposure template GUIDs its
    /// preview listed for deletion (`deleted_projects` and
    /// `deleted_templates` of the dry run). An apply reads the peer again,
    /// so it deletes only these; absent means none.
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub previewed_deletions: Vec<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct RemoteSyncResult {
    pub applied: bool,
    pub peer_product: String,
    pub peer_catalog: String,
    pub summary: BTreeMap<String, i64>,
    /// For a pull: the GUIDs of local projects it deleted, or for a
    /// preview would delete, because the peer's catalog deleted them. The
    /// page sends a preview's list back with the apply.
    pub deleted_projects: Vec<String>,
    /// The same for exposure templates the peer's catalog deleted.
    pub deleted_templates: Vec<String>,
}

pub async fn list_peers(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<Vec<PeerSummary>>>, AppError> {
    Ok(Json(ApiResponse::success(
        load_registry(&state)?
            .peers
            .iter()
            .map(Into::into)
            .collect(),
    )))
}

pub async fn add_peer(
    State(state): State<Arc<AppState>>,
    Json(request): Json<UpsertPeerRequest>,
) -> Result<Json<ApiResponse<PeerSummary>>, AppError> {
    // Storing a credential and a URL this server will then send it to is
    // configuration, so it lives behind the same grant as the rest of the
    // registry.
    let registry_path = require_registry_path(&state)?;
    let name = require_text(&request.name, "name")?;
    let base_url = validated_url(&request.base_url)?;
    let key = request
        .token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty());
    let default_id = psf_guard_core::slug::compute_default_slug(&base_url);
    let code = pairing_code(&request);
    // Everything that can refuse the request locally is checked before the
    // code is spent: a refusal after the exchange would leave a credential
    // on the peer that nothing here holds.
    if code.is_none() {
        if key.is_none() {
            return Err(AppError::BadRequest(
                "a peer needs a pairing code or an API key".into(),
            ));
        }
        if load_registry(&state)?
            .peers
            .iter()
            .any(|peer| peer.id == default_id)
        {
            return Err(AppError::BadRequest(format!(
                "a peer for {base_url} is already configured"
            )));
        }
    }
    // The exchange waits on the network, so the registry is read after it.
    let paired = match code {
        Some(code) => Some(pair(&base_url, code).await?),
        None => None,
    };
    let mut registry = load_registry(&state)?;
    let taken = |id: &str| registry.peers.iter().any(|peer| peer.id == id);
    let (id, token, catalog_id) = match paired {
        Some(paired) => {
            // A code is for one of the peer's databases, so one address may
            // be paired more than once. The ID is made unique, never refused.
            let mut id = default_id;
            let mut attempt = 1;
            while taken(&id) {
                attempt += 1;
                id = psf_guard_core::slug::compute_default_slug(&format!(
                    "{base_url} {} {attempt}",
                    paired.catalog_id
                ));
            }
            (id, paired.token, Some(paired.catalog_id))
        }
        None => {
            if taken(&default_id) {
                return Err(AppError::BadRequest(format!(
                    "a peer for {base_url} is already configured"
                )));
            }
            (
                default_id,
                key.unwrap_or_default().to_string(),
                normalized(request.catalog_id.clone()),
            )
        }
    };
    let entry = PeerEntry {
        id,
        name,
        base_url,
        token,
        catalog_id,
    };
    registry.peers.push(entry.clone());
    save(&registry, &registry_path)?;
    Ok(Json(ApiResponse::success(PeerSummary::from(&entry))))
}

pub async fn update_peer(
    State(state): State<Arc<AppState>>,
    Path(peer_id): Path<String>,
    Json(request): Json<UpsertPeerRequest>,
) -> Result<Json<ApiResponse<PeerSummary>>, AppError> {
    let registry_path = require_registry_path(&state)?;
    let name = require_text(&request.name, "name")?;
    let base_url = validated_url(&request.base_url)?;
    // An unknown peer is refused before the code is spent. The exchange
    // then runs before the registry is read again, so a refused code leaves
    // the peer as it was and the registry is not held across the wait.
    find_peer(&state, &peer_id)?;
    let paired = match pairing_code(&request) {
        Some(code) => Some(pair(&base_url, code).await?),
        None => None,
    };
    let mut registry = load_registry(&state)?;
    let catalog_id = normalized(request.catalog_id.clone());
    let peer = registry
        .peers
        .iter_mut()
        .find(|peer| peer.id == peer_id)
        .ok_or(AppError::NotFound)?;
    peer.name = name;
    peer.base_url = base_url;
    peer.catalog_id = catalog_id;
    // An absent key means "leave it alone": the browser never received it, so
    // it cannot echo it back on a rename.
    if let Some(paired) = paired {
        peer.token = paired.token;
        peer.catalog_id = Some(paired.catalog_id);
    } else if let Some(token) = request.token.as_deref().map(str::trim)
        && !token.is_empty()
    {
        peer.token = token.to_string();
    }
    let summary = PeerSummary::from(&*peer);
    save(&registry, &registry_path)?;
    Ok(Json(ApiResponse::success(summary)))
}

pub async fn remove_peer(
    State(state): State<Arc<AppState>>,
    Path(peer_id): Path<String>,
) -> Result<Json<ApiResponse<bool>>, AppError> {
    let registry_path = require_registry_path(&state)?;
    let mut registry = load_registry(&state)?;
    let before = registry.peers.len();
    registry.peers.retain(|peer| peer.id != peer_id);
    if registry.peers.len() == before {
        return Err(AppError::NotFound);
    }
    save(&registry, &registry_path)?;
    Ok(Json(ApiResponse::success(true)))
}

/// Ask a peer who it is. Reachability is a normal answer, not an error: the
/// UI shows the reason beside the peer rather than a failed request.
pub async fn check_peer(
    State(state): State<Arc<AppState>>,
    Path(peer_id): Path<String>,
) -> Result<Json<ApiResponse<PeerCheck>>, AppError> {
    let peer = find_peer(&state, &peer_id)?;
    let client = match crate::server::sync_client::SyncClient::new(&peer.base_url, &peer.token) {
        Ok(client) => client,
        Err(error) => return Ok(Json(ApiResponse::success(unreachable(error)))),
    };
    let check = match client.capabilities().await {
        Ok(capabilities) => PeerCheck {
            reachable: true,
            product: Some(capabilities.product),
            product_version: Some(capabilities.product_version),
            protocol_version: Some(capabilities.protocol_version),
            catalogs: capabilities
                .catalogs
                .iter()
                .map(|catalog| catalog.id.clone())
                .collect(),
            capabilities: capabilities.capabilities,
            error: None,
        },
        Err(error) => unreachable(error),
    };
    // The peer answers again: an activation that missed it goes now.
    if check.reachable {
        psf_guard_director::peer_reached(&state, &peer.id);
    }
    Ok(Json(ApiResponse::success(check)))
}

/// Run one direction against a peer on behalf of the UI.
///
/// Defaults are the cautious ones — dry run, reviewed grades only — so an
/// omitted field can never write more than the caller asked for.
pub async fn sync_with_peer(
    State(state): State<Arc<AppState>>,
    Path(db_id): Path<String>,
    Json(request): Json<RemoteSyncRequest>,
) -> Result<Json<ApiResponse<RemoteSyncResult>>, AppError> {
    let context = state.get_database(&db_id).ok_or(AppError::NotFound)?;
    let peer = find_peer(&state, &request.peer_id)?;
    let direction = match request.direction.as_str() {
        "pull" => RemoteDirection::Pull,
        "push_planning" => RemoteDirection::PushPlanning,
        "push_grades" => RemoteDirection::PushGrades,
        other => {
            return Err(AppError::BadRequest(format!(
                "unknown sync direction '{other}'"
            )))
        }
    };
    // A dry run is the page's preview: a newer one from the same database
    // stops it. A sync that writes is a person's work.
    let preview = request.dry_run.then(|| {
        state.jobs.previews.peer_sync.start(
            state.as_ref(),
            context.id.clone(),
            format!("Previewing a sync with {}", peer.name),
        )
    });
    let _person = (!request.dry_run)
        .then(|| state.begin_named_interactive_job(format!("a sync with {}", peer.name)));
    let stop = preview
        .as_ref()
        .map(|run| run.stop().clone())
        .unwrap_or_default();
    // One write at a time, the same lock the local applies take, so a remote
    // pull cannot land in the middle of one.
    let _guard = if request.dry_run {
        None
    } else {
        Some(state.transfers.apply_lock.lock().await)
    };
    // The calibration frames before a pull, so flat measuring is asked only
    // for the rigs it touched.
    let flats_before = if !request.dry_run && direction == RemoteDirection::Pull {
        let path = context.database_path.clone();
        tokio::task::spawn_blocking(move || {
            crate::server::flat_measure::rig_state_at(&psf_guard_core::catalog::CatalogKey::of(
                &path,
            ))
        })
        .await
        .ok()
        .flatten()
    } else {
        None
    };
    // What keeps a pull from deleting a local project the peer deleted.
    // An apply reads the peer again, so it holds to the preview's list.
    let deletions = if direction == RemoteDirection::Pull {
        let mut rules =
            crate::server::project_removal::sync_deletion_rules(&state, Some(&context.id)).await?;
        if !request.dry_run {
            rules.previewed = Some(
                request
                    .previewed_deletions
                    .iter()
                    .map(|guid| guid.trim().to_ascii_lowercase())
                    .collect(),
            );
        }
        rules
    } else {
        Default::default()
    };
    let sync = sync_remote(RemoteSyncOptions {
        direction,
        local_path: std::path::PathBuf::from(&context.database_path),
        local_id: context.id.clone(),
        peer_url: peer.base_url.clone(),
        peer_token: peer.token.clone(),
        peer_catalog: peer.catalog_id.clone(),
        reviewed_only: request.reviewed_only,
        dry_run: request.dry_run,
        with_image_data: request.with_image_data,
        stop: stop.clone(),
        deletions,
    });
    // A stopped preview drops its request to the peer; its local merge sees
    // the stop through SQLite.
    let outcome = tokio::select! {
        outcome = sync => outcome.map_err(|error| AppError::BadRequest(format!("{error:#}"))),
        () = stop.stopped() => Err(AppError::Conflict(
            "This sync preview was stopped before it finished.".into(),
        )),
    };
    if let Some(run) = &preview
        && !run.is_latest()
    {
        return Err(AppError::Conflict(
            "A newer preview of this sync replaced this one.".into(),
        ));
    }
    let outcome = outcome?;

    if !request.dry_run && direction == RemoteDirection::Pull {
        // A pull just wrote rows this database serves; drop the caches built
        // from the old contents.
        context.clear_directory_tree_cache();
        let _ = context.ensure_cache_available();
        // Planning forgets each project the pull deleted because the peer's
        // catalog deleted it.
        crate::server::project_removal::forget_synced_deletions(
            &state,
            &context.id,
            &outcome.deleted_project_guids,
        )
        .await;
    }
    // The peer answered; an activation that missed it goes once this sync
    // lets go of the apply lock. Not after a pull that wrote: the site's
    // rows may have replaced the activated ones here, and sending them back
    // would mark as sent an activation the site never got.
    if request.dry_run || direction != RemoteDirection::Pull {
        psf_guard_director::peer_reached(&state, &peer.id);
    }
    if !request.dry_run && direction == RemoteDirection::Pull {
        state.jobs.auto_stacks.touch_database(
            &context.id,
            psf_guard_stack_preview::automatic::RefreshReason::Sync,
        );
        crate::server::quality_arrival::note_arrival(&state, &context.id);
        crate::server::calibration_quality::request(&state, &context.key());
        let (flat_state, path) = (Arc::clone(&state), context.database_path.clone());
        let _ = tokio::task::spawn_blocking(move || {
            crate::server::flat_measure::queue_change(
                &flat_state,
                &psf_guard_core::catalog::CatalogKey::of(&path),
                flats_before.as_ref(),
                true,
            )
        })
        .await;
    }
    Ok(Json(ApiResponse::success(RemoteSyncResult {
        applied: outcome.applied,
        peer_product: outcome.peer_product,
        peer_catalog: outcome.peer_catalog,
        summary: outcome.summary,
        deleted_projects: outcome.deleted_project_guids,
        deleted_templates: outcome.deleted_template_guids,
    })))
}

fn pairing_code(request: &UpsertPeerRequest) -> Option<&str> {
    request
        .pairing_code
        .as_deref()
        .map(str::trim)
        .filter(|code| !code.is_empty())
}

/// Exchange a pairing code at `base_url` for this server's credential
/// there. The peer lists this server under its host name.
async fn pair(
    base_url: &str,
    code: &str,
) -> Result<crate::server::sync_client::RemotePairing, AppError> {
    let client_name =
        psf_guard_workers::remote_work::machine_name().unwrap_or_else(|| "PSF Guard".into());
    crate::server::sync_client::SyncClient::new(base_url, "")
        .map_err(|error| AppError::BadRequest(error.to_string()))?
        .pair(code, &client_name)
        .await
        .map_err(|error| AppError::BadRequest(format!("{error:#}")))
}

fn unreachable(error: anyhow::Error) -> PeerCheck {
    PeerCheck {
        reachable: false,
        product: None,
        product_version: None,
        protocol_version: None,
        catalogs: vec![],
        capabilities: vec![],
        error: Some(format!("{error:#}")),
    }
}

fn find_peer(state: &AppState, peer_id: &str) -> Result<PeerEntry, AppError> {
    load_registry(state)?
        .peers
        .into_iter()
        .find(|peer| peer.id == peer_id)
        .ok_or(AppError::NotFound)
}

/// Every registered peer, or none when this server keeps no registry. Director
/// activation reads this to know which rig databases live on another PSF Guard.
pub(crate) fn registered_peers(state: &AppState) -> Vec<PeerEntry> {
    let Some(path) = state
        .registry
        .path
        .read()
        .ok()
        .and_then(|path| path.clone())
    else {
        return vec![];
    };
    DbRegistry::load_or_init(&path)
        .map(|registry| registry.peers)
        .unwrap_or_default()
}

fn load_registry(state: &AppState) -> Result<DbRegistry, AppError> {
    let path = require_registry_path(state)?;
    DbRegistry::load_or_init(&path)
        .map_err(|error| AppError::InternalError(format!("loading registry: {error}")))
}

fn save(registry: &DbRegistry, path: &std::path::Path) -> Result<(), AppError> {
    registry
        .save(path)
        .map_err(|error| AppError::InternalError(format!("saving registry: {error}")))
}

fn require_text(value: &str, field: &str) -> Result<String, AppError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(AppError::BadRequest(format!("{field} must not be empty")));
    }
    Ok(value.to_string())
}

/// Accept only an absolute HTTP(S) URL. This server will present a stored key
/// to whatever it names, so a typo that turns into a different scheme — or a
/// relative path — must not get that far.
fn validated_url(value: &str) -> Result<String, AppError> {
    let value = value.trim().trim_end_matches('/');
    if !value.starts_with("http://") && !value.starts_with("https://") {
        return Err(AppError::BadRequest(
            "a peer URL must start with http:// or https://".into(),
        ));
    }
    if value.len() <= "https://".len() {
        return Err(AppError::BadRequest("a peer URL needs a host".into()));
    }
    Ok(value.to_string())
}

fn normalized(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peer_url_must_be_absolute_http() {
        assert!(validated_url("telescope.local").is_err());
        assert!(validated_url("file:///etc/passwd").is_err());
        assert!(validated_url("https://").is_err());
        assert_eq!(
            validated_url("  https://scope.example:3000/ ").unwrap(),
            "https://scope.example:3000"
        );
    }

    #[test]
    fn the_summary_never_carries_the_key() {
        let entry = PeerEntry {
            id: "scope".into(),
            name: "Telescope".into(),
            base_url: "https://scope.example".into(),
            token: "a-secret-key-long-enough-for-this".into(),
            catalog_id: None,
        };
        let summary = PeerSummary::from(&entry);
        assert!(summary.token_configured);
        let json = serde_json::to_string(&summary).unwrap();
        assert!(!json.contains("a-secret-key"), "{json}");
    }
}
