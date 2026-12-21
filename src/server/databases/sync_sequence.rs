//! What N.I.N.A.'s Advanced Sequencer is doing, as the PSF Guard Sync plugin
//! reports it, for the Live page.
//!
//! The plugin reads the running instructions once a second and sends a
//! report when they change, or every 15 s while a sequence runs. Reports are
//! kept in memory only: each describes the present and goes stale within
//! minutes, so a restart loses nothing worth keeping.

use std::sync::Arc;

use axum::{extract::State, http::HeaderMap, Json};
use serde::Serialize;

use crate::server::state::AppState;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_sync::remote_audit::AuditAction;
use psf_guard_sync::remote_sync::authenticated_catalog;

use psf_guard_sync::sync_sequence::*;

/// What the Live page shows about the Sync plugin on `catalog`'s rig;
/// `None` for a database the Sync plugin has never reached and that takes
/// nothing from it.
pub fn sync_live(
    state: &AppState,
    catalog: &crate::server::databases::database_context::DatabaseContext,
    now_ms: u64,
) -> Option<SyncLive> {
    // Another PSF Guard syncing with this database is not the rig's
    // Sync plugin calling: neither a paired server, nor a caller with
    // the remote API key that reports no plugin version.
    let from_plugin = |holder: &str, contact: &psf_guard_sync::sync_plugin::SyncContact| {
        use psf_guard_core::db_registry::RemoteClientKind;
        match catalog
            .settings
            .remote_image_upload
            .as_ref()
            .and_then(|config| config.client_kind(holder))
        {
            Some(RemoteClientKind::Plugin) => true,
            Some(RemoteClientKind::Peer) => false,
            None => contact.version.is_some(),
        }
    };
    let newest = state
        .remote
        .sync_contacts
        .for_catalog(&catalog.id)
        .into_iter()
        .filter(|(holder, contact)| from_plugin(holder, contact))
        .map(|(_, contact)| contact)
        .max_by_key(|contact| contact.at);
    let latest_action = state.remote.audit.latest(catalog.id.as_str());
    let problems = state.remote.audit.problems(catalog.id.as_str());
    let sequence = state.remote.sync_sequences.get(&catalog.id);
    let accepts = catalog
        .settings
        .remote_image_upload
        .as_ref()
        .is_some_and(|config| {
            config.sync_enabled || config.sync_plugin_can_reach() || config.enabled
        });
    // A Director-only rig's refused upload still shows.
    if !accepts
        && newest.is_none()
        && latest_action.is_none()
        && sequence.is_none()
        && problems.is_empty()
    {
        return None;
    }
    Some(SyncLive {
        last_contact_ms: newest
            .as_ref()
            .map(|contact| (contact.at.max(0) as u64).saturating_mul(1000)),
        plugin_version: newest.and_then(|contact| contact.version),
        latest_action,
        problems,
        sequence_stale: sequence
            .as_ref()
            .is_some_and(|status| status.is_stale(now_ms)),
        sequence,
    })
}

#[derive(Debug, serde::Deserialize)]
pub struct HistoryQuery {
    #[serde(default)]
    limit: Option<usize>,
}

/// `GET /api/db/{id}/plugin-history`: the plugins' recent actions on this
/// database from the Sync audit log, newest first, for the Live page.
pub async fn history(
    State(state): State<Arc<AppState>>,
    ctx: crate::server::databases::extract::DbContext,
    axum::extract::Query(query): axum::extract::Query<HistoryQuery>,
) -> Result<Json<ApiResponse<Vec<psf_guard_sync::remote_audit::LatestAction>>>, AppError> {
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let catalog = ctx.0.id.clone();
    let entries =
        tokio::task::spawn_blocking(move || state.remote.audit.history(catalog.as_str(), limit))
            .await
            .map_err(|error| AppError::InternalError(format!("reading plugin history: {error}")))?;
    Ok(Json(ApiResponse::success(entries)))
}

#[derive(Debug, Serialize)]
pub struct SequenceAnswer {
    accepted: bool,
    received_at_ms: u64,
}

fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

/// `POST /api/sync/v1/sequence-status`.
pub async fn report(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(report): Json<SequenceReport>,
) -> Result<Json<ApiResponse<SequenceAnswer>>, AppError> {
    let catalog = authenticated_catalog(&*state, &headers, AuditAction::SequenceStatus)?;
    let received_at_ms = now_ms();
    let status = report.into_status(received_at_ms)?;
    let accepted = state.remote.sync_sequences.record(&catalog.id, status);
    Ok(Json(ApiResponse::success(SequenceAnswer {
        accepted,
        received_at_ms,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_stacking::ids::DatabaseId;
    use uuid::Uuid;

    const TOKEN: &str = "observatory-key-long-enough-to-pass";

    fn served() -> (tempfile::TempDir, Arc<AppState>, axum::Router) {
        use axum::routing::{get, post};
        use psf_guard_core::db_registry::{DbEntry, RemoteImageUploadConfig};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rig.sqlite");
        psf_stacking::ts_schema::create_fresh_db(&path).unwrap();
        let mut access = RemoteImageUploadConfig::default();
        access.set_token(TOKEN).unwrap();
        access.sync_enabled = true;
        let entry = DbEntry {
            ts_sync: None,
            id: "observatory".into(),
            name: "Observatory".into(),
            db_path: path.to_string_lossy().into_owned(),
            image_dirs: vec![dir.path().to_string_lossy().into_owned()],
            reject_archive: None,
            remote_image_upload: Some(access),
            export_dir: None,
            process_dir: None,
            studio_dir: None,
            autoimport: None,
            scan_rules: None,
            analyze_new_frames: false,
            pair_calibrated_copies: true,
            scan_calibrated_copies: false,
            processing_overrides: None,
        };
        let state = Arc::new(
            AppState::from_databases(
                vec![entry],
                dir.path().join("cache").to_string_lossy().into_owned(),
                psf_guard_catalog::image_previews::PregenerationConfig::default(),
            )
            .unwrap(),
        );
        let router = axum::Router::new()
            .route(
                "/api/sync/v1/capabilities",
                get(psf_guard_sync::remote_sync::capabilities),
            )
            .route("/api/sync/v1/sequence-status", post(super::report))
            .with_state(state.clone());
        (dir, state, router)
    }

    async fn send(
        router: &axum::Router,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: serde_json::Value,
    ) -> (u16, serde_json::Value) {
        use tower::ServiceExt;
        let mut request = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-psf-guard-plugin-version", "1.5.0.0");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let body = if body.is_null() {
            axum::body::Body::empty()
        } else {
            axum::body::Body::from(body.to_string())
        };
        let response = router
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    #[tokio::test]
    async fn a_paired_plugin_reports_its_sequence_and_the_live_view_shows_it() {
        use psf_guard_sync::remote_audit::{AuditOutcome, AuditRecord};
        let (_dir, state, router) = served();
        let (status, capabilities) = send(
            &router,
            "GET",
            "/api/sync/v1/capabilities",
            Some(TOKEN),
            serde_json::Value::Null,
        )
        .await;
        assert_eq!(status, 200, "{capabilities}");
        assert!(capabilities["data"]["capabilities"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(SEQUENCE_STATUS_CAPABILITY)));

        let body = serde_json::json!({
            "session_id": Uuid::new_v4(), "reported_at_ms": 100, "running": true,
            "operation": "M 31 › Imaging › Smart Exposure",
            "activity": { "kind": "exposing", "target_name": "M 31", "exposure_seconds": 300.0, "completed": 3, "total": 30 },
        });
        let (status, _) = send(
            &router,
            "POST",
            "/api/sync/v1/sequence-status",
            Some("wrong-key-long-enough-to-pass-too"),
            body.clone(),
        )
        .await;
        assert!(status == 401 || status == 403, "{status}");
        assert!(state
            .remote
            .sync_sequences
            .get(&DatabaseId::from("observatory"))
            .is_none());

        let (status, answer) = send(
            &router,
            "POST",
            "/api/sync/v1/sequence-status",
            Some(TOKEN),
            body,
        )
        .await;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(answer["data"]["accepted"], true);

        state.remote.audit.record(
            "observatory",
            AuditAction::Apply,
            AuditOutcome::Ok,
            AuditRecord {
                operation: Some("merge"),
                ..Default::default()
            },
        );
        let catalog = state
            .get_database(&DatabaseId::from("observatory"))
            .unwrap();
        let live = sync_live(&state, &catalog, now_ms()).unwrap();
        assert!(live.last_contact_ms.is_some());
        assert_eq!(live.plugin_version.as_deref(), Some("1.5.0.0"));
        assert_eq!(
            live.latest_action.unwrap().operation.as_deref(),
            Some("merge")
        );
        let sequence = live.sequence.unwrap();
        assert_eq!(
            sequence.activity.unwrap().target_name.as_deref(),
            Some("M 31")
        );
        assert!(!live.sequence_stale);
    }
}
