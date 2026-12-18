use super::*;
use crate::server::director::Host;
use axum::Extension;
use psf_guard_api::access::RequestAccess;
use psf_guard_director_core::priority::{Policy, Preset, Scope};
use psf_guard_director_meta::preferences::{Effective, Settings};

pub(super) fn routes<S: Host>() -> Router<Arc<S>> {
    Router::new()
        .route("/preferences", get(defaults::<S>))
        .route("/preferences/{scope}/{id}", get(read::<S>).put(save::<S>))
        .route("/rigs/{rig}/preferences", get(effective::<S>))
        .layer(axum::extract::DefaultBodyLimit::max(
            psf_guard_director_meta::preferences::MAX_SETTINGS_BYTES,
        ))
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "ObservingDefaults")]
struct Defaults {
    global_id: Uuid,
    presets: std::collections::BTreeMap<String, Policy>,
    sites: Vec<NamedIdentity>,
}
async fn defaults<S: Host>(
    State(state): State<Arc<S>>,
) -> Result<Json<ApiResponse<Defaults>>, Error> {
    let service = enabled(&state)?;
    let sites = service.clone().query(|s| s.sites(None, 200)).await?.items;
    Ok(Json(ApiResponse::success(Defaults {
        global_id: service.instance_id,
        presets: [
            ("balanced".into(), Policy::preset(Preset::Balanced)),
            ("finish_goals".into(), Policy::preset(Preset::FinishGoals)),
            (
                "best_conditions".into(),
                Policy::preset(Preset::BestConditions),
            ),
        ]
        .into(),
        sites,
    })))
}

async fn read<S: Host>(
    State(state): State<Arc<S>>,
    Path((scope, id)): Path<(Scope, Uuid)>,
) -> Result<Json<ApiResponse<Settings>>, Error> {
    Ok(Json(ApiResponse::success(
        enabled(&state)?
            .query(move |s| s.observing_settings(scope, id))
            .await?,
    )))
}

async fn save<S: Host>(
    State(state): State<Arc<S>>,
    Path((scope, id)): Path<(Scope, Uuid)>,
    Extension(access): Extension<RequestAccess>,
    Json(settings): Json<Settings>,
) -> Response {
    // Any caller with write access saves preferences, an MCP client's API
    // token included, as it may apply rig scheduling.
    if access.role != psf_guard_api::access::AccessRole::ReadWrite {
        return Error::Denied("Saving observing preferences requires write access").into_response();
    }
    let result = async {
        if scope != settings.scope || id != settings.scope_id {
            return Err(Error::Invalid);
        }
        enabled(&state)?
            .run(move |s| s.save_observing_settings(&settings))
            .await
    }
    .await;
    match result {
        Ok(saved) => Json(ApiResponse::success(saved)).into_response(),
        Err(e) => e.into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "ObservingQuery")]
struct QueryArgs {
    #[ts(optional = nullable)]
    project_id: Option<Uuid>,
}
async fn effective<S: Host>(
    State(state): State<Arc<S>>,
    Path(rig): Path<Uuid>,
    Query(query): Query<QueryArgs>,
) -> Result<Json<ApiResponse<Effective>>, Error> {
    Ok(Json(ApiResponse::success(
        enabled(&state)?
            .query(move |s| s.effective_observing_preferences(rig, query.project_id))
            .await?,
    )))
}

/// The types this module's routes send and receive, for the browser's
/// generated types (`crate::server::api_types`).
#[cfg(test)]
pub(in crate::server) const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<Defaults>(),
        declaration::<QueryArgs>(),
        declaration::<psf_guard_director_meta::preferences::Settings>(),
        declaration::<psf_guard_director_meta::preferences::Effective>(),
    ]
};
