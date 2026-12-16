//! Seiza's models on the server, the noise model and the sharpen model:
//! where their ONNX Runtime is, what is installed, and the downloads a
//! person starts in Settings. The providers themselves are in
//! `remote_work::noise_model`.
//!
//! PSF Guard never fetches ONNX Runtime or a model by itself. Until a
//! person downloads a model and ONNX Runtime, or gives the path of an ONNX
//! Runtime they installed, the model's step is not offered and a request
//! for it fails with what to click.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::remote_work::noise_model::{self, install, Config, Installed, Model};
use crate::server::api::ApiResponse;
use crate::server::handlers::{require_database_management_allowed, update_registry, AppError};
use crate::server::state::{AppState, InteractiveJobGuard};

/// The setting the registry stores.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoiseModelSettings {
    /// An ONNX Runtime a person installed: its library, or the folder that
    /// contains it. Absent uses the one PSF Guard downloaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onnxruntime: Option<String>,
    /// Run a model on Apple's GPU and Neural Engine at once, on a server
    /// that has both. Off runs it on the backend Seiza picks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub both_engines: bool,
}

/// `PUT /api/settings/noise-model`. An absent `onnxruntime` clears the
/// path; an absent `both_engines` keeps the saved choice, so a client from
/// before the choice existed does not turn it off.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NoiseModelSettingsRequest {
    #[serde(default)]
    pub onnxruntime: Option<String>,
    #[serde(default)]
    pub both_engines: Option<bool>,
}

impl NoiseModelSettingsRequest {
    /// The settings the request asks for, where `both_engines` is the
    /// saved choice.
    fn settings(self, both_engines: bool) -> NoiseModelSettings {
        NoiseModelSettings {
            onnxruntime: self
                .onnxruntime
                .map(|path| path.trim().to_string())
                .filter(|path| !path.is_empty()),
            both_engines: self.both_engines.unwrap_or(both_engines),
        }
    }
}

static ONNXRUNTIME: RwLock<Option<PathBuf>> = RwLock::new(None);
static BOTH_ENGINES: AtomicBool = AtomicBool::new(false);

/// Use `settings` for every run and probe from now on. ONNX Runtime opens
/// once per process, so a path changed after a run needs a restart; the
/// capabilities say so.
pub fn configure(settings: Option<&NoiseModelSettings>) {
    *ONNXRUNTIME.write().unwrap_or_else(PoisonError::into_inner) = settings
        .and_then(|settings| settings.onnxruntime.as_deref())
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    BOTH_ENGINES.store(
        settings.is_some_and(|settings| settings.both_engines),
        Ordering::Relaxed,
    );
}

/// Where this server's ONNX Runtime and models are, whether a model may
/// use the GPU (Settings › GPU's main switch, as stacking reads it), and
/// whether it runs on the GPU and the Neural Engine at once.
pub fn config() -> Config {
    Config::new(
        ONNXRUNTIME
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
        crate::server::stack_preview::gpu::current().enabled,
    )
    .with_both_engines(BOTH_ENGINES.load(Ordering::Relaxed))
}

/// What this server has installed for Seiza's models, and the download
/// under way: one part of `GET /api/tools/processing`.
#[derive(Debug, Clone, Serialize)]
pub struct SeizaInstall {
    /// ONNX Runtime, the noise model and the sharpen model on this server.
    pub installed: Installed,
    /// The ONNX Runtime path a person set, when one is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onnxruntime: Option<String>,
    /// The ONNX Runtime release PSF Guard downloads for this server, or
    /// absent when it has none for this kind of computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_download: Option<String>,
    /// Whether ONNX Runtime is inside the macOS app this server runs from.
    /// The app then uses that library and no other.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub runtime_in_app: bool,
    /// The saved choice to run a model on the GPU and the Neural Engine at
    /// once. `installed.both_engines_available` is whether this server can.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub both_engines: bool,
    pub download: DownloadProgress,
}

impl SeizaInstall {
    /// Every viewer may see what is installed; folders and library paths
    /// on the server stay with the operator role.
    pub fn for_viewer(mut self) -> Self {
        self.installed.runtime_path = None;
        self.installed.folder = String::new();
        self.onnxruntime = None;
        // A problem other than "not installed" quotes a path or a loader's
        // error, and so does each backend's reason.
        let plain = |problem: &mut Option<String>, missing: &str, broken: &str| {
            if problem.as_deref().is_some_and(|text| text != missing) {
                *problem = Some(broken.to_string());
            }
        };
        plain(
            &mut self.installed.runtime_problem,
            noise_model::RUNTIME_MISSING,
            "ONNX Runtime on this server cannot be used",
        );
        plain(
            &mut self.installed.model_problem,
            noise_model::MODEL_MISSING,
            "The noise model on this server cannot be used",
        );
        plain(
            &mut self.installed.sharpen.problem,
            noise_model::SHARPEN_MODEL_MISSING,
            "The sharpen model on this server cannot be used",
        );
        self.installed.backends.clear();
        if self.download.error.is_some() {
            self.download.error = Some("The download failed".into());
            self.download.message = "The download failed".into();
        }
        self
    }
}

/// What is installed now. Opens ONNX Runtime when its library is on disk.
pub fn install_state(state: &AppState) -> SeizaInstall {
    SeizaInstall {
        installed: noise_model::SeizaEngine::new(config()).installed(),
        onnxruntime: config().onnxruntime.map(|path| path.display().to_string()),
        runtime_download: install::release().map(|_| install::ONNXRUNTIME_VERSION.to_string()),
        runtime_in_app: noise_model::running_app_library().is_some(),
        both_engines: config().both_engines,
        download: state.installs.models.progress(),
    }
}

/// PUT /api/settings/noise-model
///
/// The request gives a path on the server, so it needs database management.
pub async fn update_settings(
    State(state): State<Arc<AppState>>,
    Json(request): Json<NoiseModelSettingsRequest>,
) -> Result<Json<ApiResponse<SeizaInstall>>, AppError> {
    require_database_management_allowed(&state)?;
    let settings = request.settings(config().both_engines);
    if let Some(path) = &settings.onnxruntime {
        let given = Config {
            onnxruntime: Some(PathBuf::from(path)),
            ..config()
        };
        given.library().map_err(AppError::BadRequest)?;
    }
    let stored = (settings != NoiseModelSettings::default()).then(|| settings.clone());
    update_registry(&state, |registry| {
        registry.noise_model = stored;
        Ok(())
    })
    .await?;
    configure(Some(&settings));
    state.jobs.workers.forget_local_offers();
    let probed = Arc::clone(&state);
    let installed = tokio::task::spawn_blocking(move || install_state(&probed))
        .await
        .map_err(|error| AppError::InternalError(format!("Model probe failed: {error}")))?;
    Ok(Json(ApiResponse::success(installed)))
}

/// What a download fetches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadPart {
    /// ONNX Runtime: Microsoft's release archive, from the first of
    /// `install::SOURCES` that serves it.
    Runtime,
    /// The latest noise model Seiza publishes.
    Model,
    /// The latest sharpen model Seiza publishes.
    SharpenModel,
}

impl DownloadPart {
    /// Every part, in the order a download fetches them.
    pub const ALL: [DownloadPart; 3] = [Self::Runtime, Self::Model, Self::SharpenModel];

    /// The model the part is, when it is one.
    pub fn model(self) -> Option<Model> {
        match self {
            Self::Runtime => None,
            Self::Model => Some(Model::Noise),
            Self::SharpenModel => Some(Model::Sharpen),
        }
    }
}

/// A download of `parts`, as the job line and a wait for it say it: the
/// sharpen model's when it has that and not the noise model.
fn download_name(parts: &[DownloadPart]) -> &'static str {
    let has = |part| parts.contains(&part);
    if has(DownloadPart::SharpenModel) && !has(DownloadPart::Model) {
        "a sharpen model download"
    } else {
        "a noise model download"
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct DownloadRequest {
    pub parts: Vec<DownloadPart>,
    /// Download ONNX Runtime again when this release is installed already.
    #[serde(default)]
    pub force: bool,
}

/// A download's state, for Settings and the job line.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DownloadProgress {
    pub running: bool,
    /// The part being fetched now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<DownloadPart>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_completed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
}

/// The one download that may run at a time.
#[derive(Clone, Default)]
pub struct NoiseModelDownloads {
    progress: Arc<RwLock<DownloadProgress>>,
    /// The stop of the download under way, or of the last one.
    stop: Arc<RwLock<crate::concurrency::Stop>>,
}
/// What fetching one part of a download did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fetched {
    Downloaded,
    /// The part was installed already, so nothing was fetched.
    AlreadyInstalled,
}

impl NoiseModelDownloads {
    pub fn progress(&self) -> DownloadProgress {
        self.progress
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, change: impl FnOnce(&mut DownloadProgress)) {
        change(
            &mut self
                .progress
                .write()
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// Stop the download under way. False when none runs.
    pub fn stop(&self) -> bool {
        if !self.progress().running {
            return false;
        }
        self.stop
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .request();
        true
    }

    /// Start fetching `parts` in the background and return at once. While
    /// one download runs, another start returns its progress without
    /// starting a second. Stop, or the server stopping, ends it.
    pub fn start(
        &self,
        parts: Vec<DownloadPart>,
        force: bool,
        config: Config,
        guard: InteractiveJobGuard,
        state: &Arc<AppState>,
    ) -> DownloadProgress {
        let hold = state.shutdown.hold(download_name(&parts));
        let shutdown = Arc::clone(&state.shutdown);
        let workers = Arc::downgrade(state);
        self.start_with(
            parts,
            (guard, hold),
            async move { shutdown.begun().await },
            move |downloads, part| {
                let config = config.clone();
                async move {
                    let report = move |step: install::Step| {
                        downloads.set(|progress| {
                            progress.message = step.message;
                            progress.bytes_completed = step.bytes_done;
                            progress.bytes_total = step.bytes_total;
                        })
                    };
                    match part.model() {
                        None => install::download_runtime(&config, force, &report)
                            .await
                            .map(|runtime| {
                                if runtime.already_installed {
                                    Fetched::AlreadyInstalled
                                } else {
                                    Fetched::Downloaded
                                }
                            }),
                        Some(model) => install::download_model(&config, model, &report)
                            .await
                            .map(|_| Fetched::Downloaded),
                    }
                }
            },
            move || {
                // The step is offered as soon as both parts are in place.
                if let Some(state) = workers.upgrade() {
                    state.jobs.workers.forget_local_offers();
                }
            },
        )
    }

    /// [`Self::start`], with the work that fetches one part, what else ends
    /// it, and what runs when it ends, before its progress reads as
    /// finished, given.
    fn start_with<G, E, F, Fut>(
        &self,
        parts: Vec<DownloadPart>,
        guard: G,
        server_stop: E,
        fetch: F,
        done: impl FnOnce() + Send + 'static,
    ) -> DownloadProgress
    where
        G: Send + 'static,
        E: std::future::Future<Output = ()> + Send + 'static,
        F: Fn(Self, DownloadPart) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Fetched, String>> + Send + 'static,
    {
        {
            let mut progress = self
                .progress
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            if progress.running || parts.is_empty() {
                return progress.clone();
            }
            *progress = DownloadProgress {
                running: true,
                part: parts.first().copied(),
                message: "Starting…".into(),
                started_at: Some(unix_now()),
                ..Default::default()
            };
        }
        let stop = crate::concurrency::Stop::new();
        *self.stop.write().unwrap_or_else(PoisonError::into_inner) = stop.clone();
        let downloads = self.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let work = async {
                let mut last = Fetched::Downloaded;
                for part in parts {
                    downloads.set(|progress| {
                        progress.part = Some(part);
                        progress.bytes_completed = None;
                        progress.bytes_total = None;
                    });
                    last = fetch(downloads.clone(), part).await?;
                }
                Ok::<Fetched, String>(last)
            };
            let ended = tokio::select! {
                ended = work => ended,
                () = stop.stopped() => Err("Stopped".to_string()),
                () = server_stop => Err("The server stopped".to_string()),
            };
            // Before the download reads as finished: a page stops asking
            // once it does, so the providers it reads then must already
            // be probed with what was installed.
            done();
            downloads.set(|progress| {
                progress.running = false;
                progress.bytes_completed = None;
                progress.bytes_total = None;
                progress.finished_at = Some(unix_now());
                match ended {
                    // "Already installed" is the truer last word when nothing
                    // was fetched.
                    Ok(Fetched::AlreadyInstalled) => {}
                    Ok(Fetched::Downloaded) => progress.message = "Downloaded".into(),
                    Err(error) => {
                        if !stop.requested() {
                            tracing::error!("Model download failed: {error}");
                        }
                        progress.message = if stop.requested() {
                            "Stopped. A part that was not finished is not installed".into()
                        } else {
                            format!("The download failed: {error}")
                        };
                        progress.error = Some(error);
                    }
                }
            });
        });
        self.progress()
    }
}

/// POST /api/tools/noise-model/download
///
/// The download goes to the server's own folder, so it takes no path from
/// the client. The work continues after the request returns.
pub async fn start_download(
    State(state): State<Arc<AppState>>,
    Json(request): Json<DownloadRequest>,
) -> Result<Json<ApiResponse<DownloadProgress>>, AppError> {
    let parts: Vec<DownloadPart> = DownloadPart::ALL
        .into_iter()
        .filter(|part| request.parts.contains(part))
        .collect();
    if parts.is_empty() {
        return Err(AppError::BadRequest(
            "Choose ONNX Runtime, the noise model, the sharpen model, or several of them".into(),
        ));
    }
    if parts.contains(&DownloadPart::Runtime) && install::release().is_none() {
        return Err(AppError::BadRequest(install::NO_RELEASE.into()));
    }
    let guard = state.begin_named_interactive_job(download_name(&parts));
    let progress = state
        .installs
        .models
        .start(parts, request.force, config(), guard, &state);
    Ok(Json(ApiResponse::success(progress)))
}

/// POST /api/tools/noise-model/download/stop
pub async fn stop_download(State(state): State<Arc<AppState>>) -> Json<ApiResponse<bool>> {
    Json(ApiResponse::success(state.installs.models.stop()))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    async fn finished(downloads: &NoiseModelDownloads) -> DownloadProgress {
        for _ in 0..500 {
            let progress = downloads.progress();
            if !progress.running {
                return progress;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("the download did not end");
    }

    #[tokio::test]
    async fn a_download_fetches_its_parts_in_order_and_runs_once() {
        let downloads = NoiseModelDownloads::default();
        let fetched = Arc::new(Mutex::new(Vec::new()));
        // Whether the download still read as running when its end ran.
        let ended = Arc::new(Mutex::new(None));
        let release = Arc::new(tokio::sync::Notify::new());
        let started = {
            let (fetched, release) = (Arc::clone(&fetched), Arc::clone(&release));
            let ended = Arc::clone(&ended);
            let watched = downloads.clone();
            downloads.start_with(
                vec![DownloadPart::Runtime, DownloadPart::Model],
                (),
                std::future::pending(),
                move |downloads, part| {
                    let (fetched, release) = (Arc::clone(&fetched), Arc::clone(&release));
                    async move {
                        if part == DownloadPart::Runtime {
                            release.notified().await;
                        }
                        downloads.set(|progress| progress.message = format!("{part:?}"));
                        fetched.lock().unwrap().push(part);
                        Ok(Fetched::Downloaded)
                    }
                },
                move || *ended.lock().unwrap() = Some(watched.progress().running),
            )
        };
        assert!(started.running);
        assert_eq!(started.part, Some(DownloadPart::Runtime));
        // A second start while one runs starts nothing.
        let again = downloads.start_with(
            vec![DownloadPart::Model],
            (),
            std::future::pending(),
            |_, _| async { Err("a second download ran".to_string()) },
            || {},
        );
        assert!(again.running);
        release.notify_one();
        let done = finished(&downloads).await;
        assert_eq!(done.error, None);
        assert_eq!(done.message, "Downloaded");
        assert_eq!(
            *fetched.lock().unwrap(),
            [DownloadPart::Runtime, DownloadPart::Model]
        );
        // The tools were probed again before a page could read the
        // download as finished and stop asking.
        assert_eq!(*ended.lock().unwrap(), Some(true));
    }

    #[tokio::test]
    async fn a_failed_part_ends_the_download_with_its_reason() {
        let downloads = NoiseModelDownloads::default();
        downloads.start_with(
            DownloadPart::ALL.to_vec(),
            (),
            std::future::pending(),
            |_, part| async move {
                match part {
                    DownloadPart::Runtime => Err("the archive does not match".to_string()),
                    DownloadPart::Model | DownloadPart::SharpenModel => {
                        panic!("a model was fetched after a failure")
                    }
                }
            },
            || {},
        );
        let done = finished(&downloads).await;
        assert_eq!(done.error.as_deref(), Some("the archive does not match"));
        assert!(done.message.contains("failed"), "{}", done.message);
    }

    #[tokio::test]
    async fn stop_ends_a_download_and_reports_it_as_stopped() {
        let downloads = NoiseModelDownloads::default();
        assert!(!downloads.stop());
        downloads.start_with(
            vec![DownloadPart::Model],
            (),
            std::future::pending(),
            |_, _| std::future::pending(),
            || {},
        );
        assert!(downloads.stop());
        let done = finished(&downloads).await;
        assert_eq!(done.error.as_deref(), Some("Stopped"));
        assert!(done.message.starts_with("Stopped"), "{}", done.message);
    }

    #[test]
    fn a_request_without_both_engines_keeps_the_saved_choice() {
        let request = |json: &str| serde_json::from_str::<NoiseModelSettingsRequest>(json).unwrap();
        // A client from before the choice existed saves a path alone.
        let path_only = request(r#"{"onnxruntime": " /opt/onnx "}"#);
        assert_eq!(
            path_only.clone().settings(true),
            NoiseModelSettings {
                onnxruntime: Some("/opt/onnx".into()),
                both_engines: true,
            }
        );
        assert!(!path_only.settings(false).both_engines);
        assert!(
            request(r#"{"both_engines": true}"#)
                .settings(false)
                .both_engines
        );
        assert!(
            !request(r#"{"both_engines": false}"#)
                .settings(true)
                .both_engines
        );
        // The registry stores the choice only when it is on, and a registry
        // from before the choice reads as off.
        let on = NoiseModelSettings {
            both_engines: true,
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_string(&on).unwrap(),
            r#"{"both_engines":true}"#
        );
        assert_eq!(
            serde_json::from_str::<NoiseModelSettings>(r#"{"onnxruntime": "/opt/onnx"}"#).unwrap(),
            NoiseModelSettings {
                onnxruntime: Some("/opt/onnx".into()),
                both_engines: false,
            }
        );
    }

    #[test]
    fn a_viewer_sees_no_server_paths() {
        let install = SeizaInstall {
            installed: Installed {
                runtime_path: Some("/opt/onnx/libonnxruntime.so".into()),
                runtime_version: Some("1.31.1".into()),
                runtime_problem: Some(
                    "PSF Guard already opened ONNX Runtime at /opt/onnx/libonnxruntime.so".into(),
                ),
                model: Some("noise-v1".into()),
                model_problem: Some("/srv/psf-guard/noise-model/models/x: bad card".into()),
                sharpen: noise_model::ModelState {
                    model: Some("sharpen-v1".into()),
                    problem: Some("/srv/psf-guard/noise-model/models/y: bad card".into()),
                    identity: None,
                },
                backends: vec![noise_model::BackendLine {
                    backend: "cuda".into(),
                    unavailable: Some("/opt/onnx/libonnxruntime.so has no CUDA".into()),
                    automatic: false,
                    by_setting: false,
                }],
                folder: "/srv/psf-guard/noise-model".into(),
                ..Default::default()
            },
            onnxruntime: Some("/opt/onnx".into()),
            runtime_download: None,
            runtime_in_app: false,
            both_engines: false,
            download: DownloadProgress {
                message: "The download failed: Creating /srv/psf-guard/noise-model: denied".into(),
                error: Some("Creating /srv/psf-guard/noise-model: denied".into()),
                ..Default::default()
            },
        }
        .for_viewer();
        let json = serde_json::to_string(&install).unwrap();
        assert!(!json.contains("/opt/onnx"), "{json}");
        assert!(!json.contains("/srv/psf-guard"), "{json}");
        assert!(json.contains("1.31.1"));
        assert!(json.contains("cannot be used"), "{json}");
        assert!(
            json.contains("The sharpen model on this server cannot be used"),
            "{json}"
        );
        // "Not installed" is no secret and stays as it is.
        let missing = SeizaInstall {
            installed: Installed {
                runtime_problem: Some(noise_model::RUNTIME_MISSING.into()),
                model_problem: Some(noise_model::MODEL_MISSING.into()),
                sharpen: noise_model::ModelState {
                    problem: Some(noise_model::SHARPEN_MODEL_MISSING.into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            onnxruntime: None,
            runtime_download: None,
            runtime_in_app: false,
            both_engines: false,
            download: DownloadProgress::default(),
        }
        .for_viewer();
        assert_eq!(
            missing.installed.runtime_problem.as_deref(),
            Some(noise_model::RUNTIME_MISSING)
        );
        assert_eq!(
            missing.installed.sharpen.problem.as_deref(),
            Some(noise_model::SHARPEN_MODEL_MISSING)
        );
    }

    #[test]
    fn a_download_s_parts_are_read_and_named_by_what_they_fetch() {
        let request: DownloadRequest = serde_json::from_value(serde_json::json!({
            "parts": ["sharpen_model", "runtime"],
        }))
        .unwrap();
        assert_eq!(
            request.parts,
            [DownloadPart::SharpenModel, DownloadPart::Runtime]
        );
        assert_eq!(DownloadPart::Runtime.model(), None);
        assert_eq!(DownloadPart::Model.model(), Some(Model::Noise));
        assert_eq!(DownloadPart::SharpenModel.model(), Some(Model::Sharpen));
        assert_eq!(download_name(&request.parts), "a sharpen model download");
        assert_eq!(
            download_name(&[DownloadPart::Runtime]),
            "a noise model download"
        );
        assert_eq!(download_name(&DownloadPart::ALL), "a noise model download");
    }

    #[tokio::test]
    async fn a_part_installed_already_keeps_its_message_and_a_download_says_downloaded() {
        for (fetched, said) in [
            (
                Fetched::AlreadyInstalled,
                "ONNX Runtime 1.0 is already installed",
            ),
            (Fetched::Downloaded, "Downloaded"),
        ] {
            let downloads = NoiseModelDownloads::default();
            downloads.start_with(
                vec![DownloadPart::Runtime],
                (),
                std::future::pending(),
                move |downloads, _| async move {
                    downloads.set(|progress| {
                        progress.message = "ONNX Runtime 1.0 is already installed".into()
                    });
                    Ok(fetched)
                },
                || {},
            );
            assert_eq!(finished(&downloads).await.message, said);
        }
    }

    #[tokio::test]
    async fn the_sharpen_model_is_fetched_after_onnx_runtime_and_the_noise_model() {
        let downloads = NoiseModelDownloads::default();
        let fetched = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&fetched);
        downloads.start_with(
            DownloadPart::ALL.to_vec(),
            (),
            std::future::pending(),
            move |_, part| {
                seen.lock().unwrap().push(part);
                async { Ok(Fetched::Downloaded) }
            },
            || {},
        );
        let done = finished(&downloads).await;
        assert_eq!(done.error, None);
        assert_eq!(done.part, Some(DownloadPart::SharpenModel));
        assert_eq!(*fetched.lock().unwrap(), DownloadPart::ALL);
        assert_eq!(
            serde_json::to_value(done.part).unwrap(),
            serde_json::json!("sharpen_model")
        );
    }
}
