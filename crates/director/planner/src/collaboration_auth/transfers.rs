//! Host-owned file transport. Queue checkpoints live in the meta store.
use super::*;
use crate::Host;
use psf_guard_director_meta::transfer::{
    Destination, FileDelivery, Job, State as TransferState, TransferPolicy,
};
use psf_stacking::ids::DatabaseId;
use workflows::evidence::{self, Selection};
pub mod prepare;
pub mod worker;

#[derive(Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "TransferRequest")]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub selection: Selection,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub output: Option<Output>,
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub confirm_wbpp_membership: bool,
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub automatic: bool,
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub upload_pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<Uuid>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub source_versions: std::collections::BTreeMap<Uuid, String>,
}

impl Request {
    pub fn review_required(&self, manifest: &Value) -> bool {
        !(self.automatic || self.upload_pending)
            || manifest["review_reasons"]
                .as_array()
                .is_some_and(|reasons| !reasons.is_empty())
    }
}

#[derive(Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "TransferOutputKey")]
#[serde(deny_unknown_fields)]
pub struct Output {
    job_id: String,
    group_index: usize,
    revision: String,
}

/// A stack of the selection's target and filter that a transfer can send
/// in place of the raw frames.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "TransferOutput")]
pub struct OutputChoice {
    job_id: String,
    group_index: usize,
    revision: String,
    label: String,
    /// Made by the external stacking program, which records no list of the
    /// frames it integrated.
    wbpp: bool,
    /// Integrates exactly the selected frames that were accepted.
    matches_selection: bool,
}

impl OutputChoice {
    /// The part of this choice a transfer request sends back.
    fn key(self) -> Output {
        Output {
            job_id: self.job_id,
            group_index: self.group_index,
            revision: self.revision,
        }
    }
}

/// `{"outputs": …}`: the stacks a transfer of a selection can send.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "TransferOutputs")]
pub struct Outputs {
    outputs: Vec<OutputChoice>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub name: String,
    pub kind: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub modified: u128,
    pub hash: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Package {
    pub staging_root: PathBuf,
    #[serde(default)]
    pub owner: Option<String>,
    pub catalog_id: Uuid,
    pub rig_id: Uuid,
    pub base_url: String,
    pub agent_id: String,
    pub project: String,
    pub label: String,
    pub catalog: DatabaseId,
    pub manifest: Value,
    pub guard: String,
    pub artifacts: Vec<Artifact>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Default, Serialize)]
pub struct Progress {
    job_id: Option<Uuid>,
    file: String,
    bytes: u64,
}

pub fn routes<S: Host>() -> Router<Arc<S>> {
    Router::new().route("/transfers", axum::routing::get(activity::<S>))
}

/// The transfer jobs and each connection's transfer policy. A server that
/// runs no Director service lists no jobs and leaves out the policies.
///
/// The jobs are the summaries the meta store keeps, which have the fields of
/// [`TransferView`].
#[derive(Serialize, ts_rs::TS)]
struct TransferActivity {
    #[ts(as = "Vec<TransferView>")]
    jobs: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    policies: Option<Vec<TransferPolicy>>,
}

async fn activity<S: Host>(
    State(state): State<Arc<S>>,
) -> Result<Json<ApiResponse<TransferActivity>>, Error> {
    let Some(service) = state.director().cloned() else {
        return Ok(Json(ApiResponse::success(TransferActivity {
            jobs: Vec::new(),
            policies: None,
        })));
    };
    let jobs = jobs(&state).await?;
    let policies = service.clone().query(|s| s.transfer_policies()).await?;
    Ok(Json(ApiResponse::success(TransferActivity {
        jobs,
        policies: Some(policies),
    })))
}

/// The transfer jobs as the transfers route lists them, with the upload in
/// progress filled in. Empty when the server runs no Director service.
pub async fn jobs<S: Host>(state: &Arc<S>) -> Result<Vec<Value>, Error> {
    let Some(service) = state.director().cloned() else {
        return Ok(Vec::new());
    };
    let mut jobs = service.clone().query(|s| s.transfer_activity()).await?;
    let progress = service
        .collaboration
        .transfers
        .lock()
        .map_err(|_| Error::Internal)?
        .clone();
    for job in &mut jobs {
        if progress
            .job_id
            .is_some_and(|id| job["id"] == id.to_string())
            && job["state"] == "uploading"
        {
            job["current_file"] = json!(progress.file);
            job["sent_bytes"] = json!(progress.bytes);
        }
    }
    Ok(jobs)
}

/// A transfer job as the browser shows it, with its progress.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "TransferJob")]
struct TransferView {
    id: Uuid,
    connection_id: Uuid,
    revision: u64,
    state: TransferState,
    /// The catalog the request selected frames from.
    #[ts(type = "string")]
    catalog: Value,
    label: String,
    total_files: usize,
    completed_files: usize,
    total_bytes: u64,
    completed_bytes: u64,
    current_file: String,
    sent_bytes: u64,
    error: Option<String>,
    next_attempt_ms: u64,
    warnings: Option<Vec<String>>,
    /// Always empty here: the manifest has a route of its own.
    manifest: Option<()>,
    automatic: bool,
}

/// `{"transfer": …}`: the job a start or a control changed.
#[derive(Serialize, ts_rs::TS)]
struct TransferChanged {
    transfer: TransferView,
}

fn view(job: &Job, progress: &Progress) -> TransferView {
    let package = job
        .package
        .as_ref()
        .and_then(|p| serde_json::from_value::<Package>(p.clone()).ok());
    let total = package
        .as_ref()
        .map_or(0, |p| p.artifacts.iter().map(|a| a.bytes).sum::<u64>());
    let done = package.as_ref().map_or(0, |p| {
        p.artifacts
            .iter()
            .filter(|a| job.completed.contains(&a.name))
            .map(|a| a.bytes)
            .sum::<u64>()
    });
    let active = progress.job_id == Some(job.id) && job.state == TransferState::Uploading;
    TransferView {
        id: job.id,
        connection_id: job.connection_id,
        revision: job.revision,
        state: job.state,
        catalog: job.request["selection"]["catalog"].clone(),
        label: package
            .as_ref()
            .map_or("Preparing contribution files", |p| p.label.as_str())
            .to_owned(),
        total_files: package.as_ref().map_or(0, |p| p.artifacts.len()),
        completed_files: job.completed.len(),
        total_bytes: total,
        completed_bytes: done,
        current_file: if active {
            progress.file.clone()
        } else {
            String::new()
        },
        sent_bytes: if active { progress.bytes } else { 0 },
        error: job.error.clone(),
        next_attempt_ms: job.next_attempt_ms,
        warnings: package.as_ref().map(|p| p.warnings.clone()),
        manifest: None,
        automatic: psf_guard_director_meta::transfer::automatic(job),
    }
}

pub async fn start<S: Host>(
    state: &Arc<S>,
    service: Arc<Service>,
    b: &ConnectionBinding,
    mut request: Request,
    upload_pending: bool,
) -> Result<Value, Failure> {
    if state.shutdown().is_stopping() {
        return Err(Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "Server is stopping; try again after restart",
        ));
    }
    if b.state != ConnectionState::Registered {
        return Err(conflict());
    }
    let catalogs = background::catalogs(state, service.clone(), b.rig_id).await?;
    if catalogs.len() != 1 || catalogs[0].1.catalog().id.as_str() != request.selection.catalog {
        return Err(conflict());
    }
    let connection = b.id;
    request.automatic = false;
    let selection = request.selection.clone();
    let review_required = service
        .clone()
        .query(move |s| {
            s.transfer_review_required(
                connection,
                selection.import_id,
                selection.panel,
                &selection.image_guids,
            )
        })
        .await?;
    request.upload_pending = upload_pending && !review_required;
    request.attempt = upload_pending.then(Uuid::new_v4);
    request.source_versions.clear();
    let value = serde_json::to_value(request).map_err(|_| invalid())?;
    let now = workflows::now_ms()?;
    let job = service
        .run(move |s| s.create_transfer(connection, value, now))
        .await?;
    reply(TransferChanged {
        transfer: view(&job, &Progress::default()),
    })
}

pub async fn control(
    service: Arc<Service>,
    b: &ConnectionBinding,
    id: Uuid,
    revision: u64,
    action: String,
) -> Result<Value, Failure> {
    let connection = b.id;
    let job = service
        .run(move |s| {
            if s.transfer(id)?
                .is_none_or(|j| j.connection_id != connection)
            {
                return Err(StoreError::NotFound);
            }
            s.control_transfer(id, revision, &action)
        })
        .await?;
    reply(TransferChanged {
        transfer: view(&job, &Progress::default()),
    })
}

pub async fn outputs<S: Host>(
    state: &Arc<S>,
    service: Arc<Service>,
    b: &ConnectionBinding,
    selection: Selection,
) -> Result<Value, Failure> {
    let (catalog, import) = prepare::context(state, service, b, &selection).await?;
    reply(blocking(move || prepare::outputs(&catalog, &import, &selection)).await??)
}

/// `{"transfer_manifest": …}`: what a transfer job sends.
///
/// The manifest is what the collaboration server receives. The browser
/// shows its files; the rest is listed as `unknown`.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "TransferManifestReply")]
struct TransferManifest {
    #[ts(
        type = "{ version: number; task: string; night: string | null; panel: number; files: Array<{ kind: string; source: { path: string; bytes: number } }>; [key: string]: unknown }"
    )]
    transfer_manifest: Value,
}

pub async fn manifest_view(
    service: Arc<Service>,
    b: &ConnectionBinding,
    id: Uuid,
    revision: u64,
) -> Result<Value, Failure> {
    let connection = b.id;
    let job = service
        .query(move |s| s.transfer(id))
        .await?
        .ok_or_else(invalid)?;
    if job.connection_id != connection || job.revision != revision {
        return Err(conflict());
    }
    let package: Package =
        serde_json::from_value(job.package.ok_or_else(invalid)?).map_err(|_| invalid())?;
    reply(TransferManifest {
        transfer_manifest: package.manifest,
    })
}

pub fn spawn<S: Host>(state: Arc<S>) {
    worker::spawn(state);
}

#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<Request>(),
        declaration::<Output>(),
        declaration::<Outputs>(),
        declaration::<OutputChoice>(),
        declaration::<TransferView>(),
        declaration::<TransferActivity>(),
        declaration::<TransferChanged>(),
        declaration::<TransferManifest>(),
    ]
};

pub async fn policy<S: Host>(
    state: &Arc<S>,
    service: Arc<Service>,
    b: &ConnectionBinding,
    automatic: bool,
    mode: String,
) -> Result<Value, Failure> {
    let catalogs = background::catalogs(state, service.clone(), b.rig_id).await?;
    if catalogs.len() != 1 {
        return Err(conflict());
    }
    let (connection, catalog) = (b.id, catalogs[0].0.id);
    service
        .run(move |s| s.set_transfer_policy(connection, catalog, automatic, &mode))
        .await?;
    reply(psf_guard_api::response::Saved { saved: true })
}
