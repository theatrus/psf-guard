//! `psf-guard worker`: run tasks for a PSF Guard server on this machine.
//!
//! The worker registers what it can run, claims tasks from the server one
//! at a time, and answers for each with its outputs. In shared mode it
//! reads a task's files where the server keeps them, through the maps it
//! was given; otherwise, or for a file it cannot see, the files go through
//! the server. See `docs/REMOTE_WORKERS.md`.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::StatusCode;
use tokio::io::AsyncWriteExt;

use crate::cli::args::WorkerFilesArg;
use psf_guard_workers::remote_work::protocol::{
    valid_file_name, Assignment, Completion, Failure, FileAccess, FileMode, PathMap, ProbeAnswer,
    ProbeResult, Progress, ProgressReply, Registered, Registration, WrittenOutput, DIGEST_HEADER,
    FRAMES_HEADER, LEASE_HEADER, MAX_SLOTS, PROTOCOL_VERSION,
};
use psf_guard_workers::remote_work::{file_digest, map_path, LocalTools, WorkChoice};
use psf_stacking::concurrency::Stop;

pub mod control;
pub mod login;
pub mod service;
pub mod settings;

pub use control::{WorkerControl, WorkerStatus};
pub use settings::WorkerSettings;

/// The worker command's arguments, as the command line gives them.
pub struct WorkerArgs {
    pub server: String,
    pub token: Option<String>,
    pub name: Option<String>,
    pub files: WorkerFilesArg,
    pub maps: Vec<String>,
    pub work_dir: Option<String>,
    pub rc_astro: Option<String>,
    /// The GraXpert program, when it is not where GraXpert's installer
    /// puts it.
    pub graxpert: Option<String>,
    /// An ONNX Runtime the person installed, for the noise model.
    pub onnxruntime: Option<String>,
    /// Run a model on Apple's GPU and Neural Engine at once, on a computer
    /// that has both.
    pub both_engines: bool,
    pub work: Vec<String>,
    pub slots: usize,
}

/// How a worker runs, once its arguments are read.
pub struct WorkerOptions {
    /// The server's address, without a trailing slash.
    pub server: String,
    pub token: String,
    pub name: String,
    pub files: FileAccess,
    pub work_dir: PathBuf,
    pub tools: LocalTools,
    /// The work it takes.
    pub work: WorkChoice,
    /// How many tasks it runs at once.
    pub slots: usize,
    /// What it is doing, and its pause and quit controls.
    pub control: WorkerControl,
}

/// The longest wait between attempts to reach the server.
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// A session that lasted this long was a working one: the worker joins again
/// at once when the server forgets it. After a shorter one it waits first,
/// since another worker with the same token and name may keep replacing it.
const STEADY_SESSION: Duration = Duration::from_secs(60);
/// How long a stopped task waits for its tool to stop before its scratch
/// folder is removed.
const TOOL_STOP_LIMIT: Duration = Duration::from_secs(30);
/// How often a running task reports, at most: a stack build's card shows
/// the worker's frames this soon.
const EVENT_INTERVAL: Duration = Duration::from_secs(2);
/// The most events one progress report carries, so a backlog goes in
/// reports of a bounded size.
const EVENTS_PER_REPORT: usize = 200;
/// How long a finished task keeps trying to send its last events.
const FLUSH_LIMIT: Duration = Duration::from_secs(120);

/// Where the worker's settings come from.
pub enum WorkerLaunch {
    /// The command line's arguments.
    Arguments(Box<WorkerArgs>),
    /// A settings file.
    Settings(PathBuf),
}

pub fn run(launch: WorkerLaunch) -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::filter::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::filter::EnvFilter::new("info")),
        )
        .try_init();
    let runtime = tokio::runtime::Runtime::new()?;
    let control = WorkerControl::default();
    {
        let control = control.clone();
        runtime.spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            control.quit();
        });
    }
    runtime.block_on(run_with(launch, control))
}

/// Run the worker in the menu bar or the system tray, with the settings at
/// `settings`. Desktop app builds only.
#[cfg(feature = "tauri")]
pub fn run_tray(settings: PathBuf) -> Result<()> {
    crate::desktop::worker_tray::run(settings)
}

#[cfg(not(feature = "tauri"))]
pub fn run_tray(_settings: PathBuf) -> Result<()> {
    anyhow::bail!(
        "This build has no menu bar or tray; run `psf-guard worker --config FILE` instead, \
         or install the desktop app"
    )
}

/// Run a worker until `control` quits it or the server refuses its token.
/// The status explains why the worker stopped.
pub async fn run_with(launch: WorkerLaunch, control: WorkerControl) -> Result<()> {
    let prepared = match launch {
        WorkerLaunch::Arguments(args) => options(*args),
        WorkerLaunch::Settings(path) => WorkerSettings::load(&path).and_then(|settings| {
            let settings = settings.with_context(|| {
                format!(
                    "There are no worker settings at {}; set up the worker in PSF Guard's \
                     Settings › Workers, or start it with --server",
                    path.display()
                )
            })?;
            settings.validate()?;
            options(settings.into_args())
        }),
    };
    let served = match prepared {
        Ok(mut options) => {
            options.control = control.clone();
            let quitting = control.clone();
            serve(options, async move { quitting.quitting().await }).await
        }
        Err(error) => Err(error),
    };
    control.update(|status| {
        status.tasks.clear();
        match &served {
            Ok(()) => status.connection = control::Connection::Stopped,
            Err(error) => {
                status.connection = control::Connection::Failed;
                status.problem = Some(format!("{error:#}"));
            }
        }
    });
    served
}

fn options(args: WorkerArgs) -> Result<WorkerOptions> {
    let token = args
        .token
        .or_else(|| std::env::var("PSF_GUARD_WORKER_TOKEN").ok())
        .filter(|token| !token.trim().is_empty())
        .context(
            "Give the worker token with --token or PSF_GUARD_WORKER_TOKEN; \
             create one in the server's Settings › Workers",
        )?;
    let maps = args
        .maps
        .iter()
        .map(|map| {
            let (server, local) = map
                .split_once('=')
                .with_context(|| format!("--map must be SERVER=LOCAL, not '{map}'"))?;
            anyhow::ensure!(
                !server.is_empty() && !local.is_empty(),
                "--map must be SERVER=LOCAL, not '{map}'"
            );
            Ok(PathMap {
                server: server.into(),
                local: local.into(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mode = if args.files == WorkerFilesArg::Shared || !maps.is_empty() {
        FileMode::Shared
    } else {
        FileMode::Remote
    };
    let rc_astro =
        psf_guard_workers::remote_work::rc_astro::locate(args.rc_astro.as_deref().map(Path::new));
    Ok(WorkerOptions {
        server: args.server.trim_end_matches('/').to_string(),
        token: token.trim().to_string(),
        name: args.name.unwrap_or_else(host_name),
        files: FileAccess { mode, maps },
        work_dir: args
            .work_dir
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("psf-guard-worker")),
        tools: LocalTools {
            rc_astro,
            graxpert: psf_guard_workers::remote_work::graxpert::locate(
                args.graxpert.as_deref().map(Path::new),
            ),
            // A worker runs a model on the backend Seiza picks for this
            // machine, or on the GPU and the Neural Engine at once when its
            // own settings ask for both; the server's GPU switch and choice
            // of engines are for the server's own runs.
            seiza_models: Some(
                psf_guard_workers::remote_work::noise_model::SeizaEngine::new(
                    psf_guard_workers::remote_work::noise_model::Config::new(
                        args.onnxruntime.map(PathBuf::from),
                        true,
                    )
                    .with_both_engines(args.both_engines),
                ),
            ),
            compute: None,
            yield_to_person: None,
            this_server: false,
            slots: args.slots,
            stack_channel: Some(psf_guard_stack_preview::remote_channel::execute),
        },
        work: WorkChoice::parse(&args.work).map_err(anyhow::Error::msg)?,
        control: WorkerControl::default(),
        slots: {
            anyhow::ensure!(
                (1..=MAX_SLOTS).contains(&args.slots),
                "--slots must be from 1 to {MAX_SLOTS}, not {}",
                args.slots
            );
            args.slots
        },
    })
}

/// This machine's host name, or "worker" when it cannot be read. It is read
/// without starting a process, which on Windows would open a console window
/// for the tray worker.
fn host_name() -> String {
    psf_guard_core::machine::name().unwrap_or_else(|| "worker".into())
}

/// Why a request to the server failed.
#[derive(Debug)]
enum ClientError {
    /// The token is not valid: the worker cannot go on.
    Denied(String),
    /// The server does not know this session, such as after it restarted:
    /// the worker registers again.
    UnknownSession,
    /// The task was stopped, or went to another worker after this
    /// worker's lease ran out.
    NotCurrent,
    /// This worker is stopping.
    Stopping,
    /// The server refused the request, or could not be reached.
    Other(String),
    /// The task failed.
    Task(psf_guard_workers::remote_work::TaskError),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Denied(message) | ClientError::Other(message) => {
                formatter.write_str(message)
            }
            ClientError::UnknownSession => formatter.write_str("The server forgot this worker"),
            ClientError::NotCurrent => formatter.write_str(
                "The task was stopped, or went to another worker after this worker's lease ran out",
            ),
            ClientError::Stopping => formatter.write_str("This worker is stopping"),
            ClientError::Task(failure) => failure.fmt(formatter),
        }
    }
}

/// The server's workers API, as this worker's session sees it.
struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl Client {
    fn new(server: &str, token: &str) -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .user_agent(concat!("psf-guard-worker/", env!("CARGO_PKG_VERSION")))
                .build()
                .context("building the worker's HTTP client")?,
            base: format!("{server}/api/workers/v1"),
            token: token.to_string(),
        })
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.token)
    }

    /// Send `request` and read the error message of a refusal.
    async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, ClientError> {
        let response = request.send().await.map_err(unreachable)?;
        if response.status().is_success() {
            return Ok(response);
        }
        Err(Self::refusal(response).await)
    }

    /// Where a proxy would limit this worker's uploads, and the nginx
    /// setting that does: the workers' path on the server as this worker
    /// reaches it, sub-path included.
    fn upload_limit(&self) -> String {
        let path = reqwest::Url::parse(&self.base)
            .map(|url| url.path().trim_end_matches('/').to_string())
            .unwrap_or_else(|_| "/api/workers/v1".into());
        format!("its upload limit for {path}/, such as nginx's client_max_body_size")
    }

    /// What a refusal means: its error message, by its status.
    async fn refusal(response: reqwest::Response) -> ClientError {
        let status = response.status();
        let message = response
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|body| body.get("error")?.as_str().map(str::to_string))
            .unwrap_or_else(|| format!("The server answered {status}"));
        match status {
            StatusCode::UNAUTHORIZED => ClientError::Denied(message),
            StatusCode::NOT_FOUND => ClientError::UnknownSession,
            StatusCode::CONFLICT => ClientError::NotCurrent,
            _ => ClientError::Other(message),
        }
    }

    async fn json<T: serde::de::DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, ClientError> {
        self.send(request).await?.json().await.map_err(|error| {
            ClientError::Other(format!("The server's answer could not be read: {error}"))
        })
    }

    async fn register(&self, registration: &Registration) -> Result<Registered, ClientError> {
        self.json(
            self.request(reqwest::Method::POST, "/register")
                .timeout(Duration::from_secs(60))
                .json(registration),
        )
        .await
    }

    async fn answer_probe(
        &self,
        session: &str,
        answer: &ProbeAnswer,
    ) -> Result<ProbeResult, ClientError> {
        self.json(
            self.request(reqwest::Method::POST, &format!("/sessions/{session}/probe"))
                .timeout(Duration::from_secs(60))
                .json(answer),
        )
        .await
    }

    async fn claim(
        &self,
        session: &str,
        poll: Duration,
    ) -> Result<Option<Assignment>, ClientError> {
        let response = self
            .send(
                self.request(reqwest::Method::POST, &format!("/sessions/{session}/claim"))
                    .timeout(poll + Duration::from_secs(30)),
            )
            .await?;
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        response
            .json()
            .await
            .map(Some)
            .map_err(|error| ClientError::Other(format!("The task could not be read: {error}")))
    }

    /// Ask the server for a side request: something a person asked this
    /// worker for that is not work for a slot.
    async fn side_request(
        &self,
        session: &str,
        poll: Duration,
    ) -> Result<Option<psf_guard_workers::remote_work::protocol::SideRequest>, ClientError> {
        let response = self
            .send(
                self.request(reqwest::Method::POST, &format!("/sessions/{session}/side"))
                    .timeout(poll + Duration::from_secs(30)),
            )
            .await?;
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        response
            .json()
            .await
            .map(Some)
            .map_err(|error| ClientError::Other(format!("The request could not be read: {error}")))
    }

    async fn side_answer(
        &self,
        session: &str,
        id: &str,
        answer: &psf_guard_workers::remote_work::protocol::SideAnswer,
    ) -> Result<(), ClientError> {
        self.send(
            self.request(
                reqwest::Method::POST,
                &format!("/sessions/{session}/side/{id}"),
            )
            .json(answer),
        )
        .await
        .map(|_| ())
    }

    async fn leave(&self, session: &str) {
        let _ = self
            .send(
                self.request(reqwest::Method::POST, &format!("/sessions/{session}/leave"))
                    .timeout(Duration::from_secs(10)),
            )
            .await;
    }

    fn task(
        &self,
        method: reqwest::Method,
        session: &str,
        assignment: &Assignment,
        rest: &str,
    ) -> reqwest::RequestBuilder {
        self.request(
            method,
            &format!("/sessions/{session}/tasks/{}/{rest}", assignment.task),
        )
        .header(LEASE_HEADER, &assignment.lease)
    }

    async fn progress(
        &self,
        session: &str,
        assignment: &Assignment,
        progress: &Progress,
    ) -> Result<ProgressReply, ClientError> {
        self.json(
            self.task(reqwest::Method::POST, session, assignment, "progress")
                .timeout(Duration::from_secs(30))
                .json(progress),
        )
        .await
    }

    async fn preview(
        &self,
        session: &str,
        assignment: &Assignment,
        png: Vec<u8>,
        frames: u32,
    ) -> Result<(), ClientError> {
        self.send(
            // Short: the heartbeat waits for it, and a later image replaces
            // one that does not arrive.
            self.task(reqwest::Method::PUT, session, assignment, "preview")
                .timeout(Duration::from_secs(10))
                .header(FRAMES_HEADER, frames)
                .header(reqwest::header::CONTENT_TYPE, "image/png")
                .body(png),
        )
        .await
        .map(drop)
    }

    async fn download(
        &self,
        session: &str,
        assignment: &Assignment,
        name: &str,
        to: &Path,
    ) -> Result<(), ClientError> {
        let mut response = self
            .send(self.task(
                reqwest::Method::GET,
                session,
                assignment,
                &format!("inputs/{name}"),
            ))
            .await?;
        let mut file = tokio::fs::File::create(to)
            .await
            .map_err(|error| ClientError::Other(format!("Writing {}: {error}", to.display())))?;
        while let Some(chunk) = response.chunk().await.map_err(|error| {
            ClientError::Other(format!("The download of {name} broke off: {error}"))
        })? {
            file.write_all(&chunk).await.map_err(|error| {
                ClientError::Other(format!("Writing {}: {error}", to.display()))
            })?;
        }
        file.flush()
            .await
            .map_err(|error| ClientError::Other(format!("Writing {}: {error}", to.display())))
    }

    async fn upload(
        &self,
        session: &str,
        assignment: &Assignment,
        name: &str,
        from: &Path,
        sha256: &str,
    ) -> Result<(), ClientError> {
        let file = tokio::fs::File::open(from)
            .await
            .map_err(|error| ClientError::Other(format!("Reading {}: {error}", from.display())))?;
        let length = file.metadata().await.map(|metadata| metadata.len()).ok();
        let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::with_capacity(
            file,
            psf_guard_core::file_body::CHUNK,
        ));
        let mut request = self
            .task(
                reqwest::Method::PUT,
                session,
                assignment,
                &format!("outputs/{name}"),
            )
            .header(DIGEST_HEADER, sha256)
            .body(body);
        if let Some(length) = length {
            request = request.header(reqwest::header::CONTENT_LENGTH, length);
        }
        let size = length.map_or(String::new(), |bytes| {
            format!(" ({} MB)", bytes.div_ceil(1_000_000))
        });
        let response = match request.send().await {
            Ok(response) => response,
            Err(error) if error.is_connect() => return Err(unreachable(error)),
            // A proxy that refuses an upload stops reading it, after a while
            // for nginx, and the connection breaks before its answer arrives.
            Err(error) => {
                return Err(ClientError::Other(format!(
                    "The upload of {name}{size} broke off: {error}. If a proxy runs in front \
                     of the server, check {}.",
                    self.upload_limit()
                )))
            }
        };
        // PSF Guard takes outputs up to 16 GiB and refuses a larger one with
        // 400: a 413 comes from a proxy in front of it.
        if response.status() == StatusCode::PAYLOAD_TOO_LARGE {
            return Err(ClientError::Other(format!(
                "A proxy in front of the server refused {name}{size} as too large \
                 (413 Payload Too Large). Raise {}.",
                self.upload_limit()
            )));
        }
        if !response.status().is_success() {
            return Err(Self::refusal(response).await);
        }
        Ok(())
    }

    async fn complete(
        &self,
        session: &str,
        assignment: &Assignment,
        completion: &Completion,
    ) -> Result<(), ClientError> {
        self.send(
            self.task(reqwest::Method::POST, session, assignment, "complete")
                .json(completion),
        )
        .await
        .map(drop)
    }

    async fn fail(
        &self,
        session: &str,
        assignment: &Assignment,
        failure: psf_guard_workers::remote_work::TaskError,
    ) -> Result<(), ClientError> {
        self.send(
            self.task(reqwest::Method::POST, session, assignment, "fail")
                .timeout(Duration::from_secs(30))
                .json(&Failure {
                    error: failure.message,
                    cause: failure.cause,
                }),
        )
        .await
        .map(drop)
    }
}

/// What every slot of a joined worker shares: the client, the options and
/// the session.
struct Joined {
    client: Client,
    options: WorkerOptions,
    session: String,
    poll: Duration,
    heartbeat: Duration,
}

/// How a slot stopped claiming tasks.
enum SlotEnd {
    /// The worker is stopping.
    Stopped,
    /// The server forgot the session: the worker registers again.
    Rejoin,
    /// The server refused the token.
    Denied(String),
}

/// Run tasks for the server until `shutdown` completes, up to
/// `options.slots` at once. Returns an error only when the server refuses
/// the token.
pub async fn serve(options: WorkerOptions, shutdown: impl Future<Output = ()>) -> Result<()> {
    let client = Client::new(&options.server, &options.token)?;
    tokio::pin!(shutdown);
    let (tools, work) = (options.tools.clone(), options.work.clone());
    let (mut offers, problem) = tokio::task::spawn_blocking(move || {
        tools.offers(psf_stacking::concurrency::logical_cores(), &work)
    })
    .await?;
    offers.slots = options.slots;
    if offers.rc_astro.is_empty() {
        // Without RC-Astro tools, a worker may still take stack builds and
        // run the other processing steps: Seiza's models and GraXpert.
        let others = offers
            .steps
            .iter()
            .any(|offer| !psf_guard_workers::remote_work::steps::is_rc_astro(&offer.provider));
        let then = match (offers.work.is_empty(), others) {
            (true, false) => "this worker has no work to accept yet",
            (true, true) => "this worker accepts only the processing steps that are not RC-Astro's",
            (false, false) => "this worker accepts stack builds only",
            (false, true) => {
                "this worker accepts stack builds and the processing steps that are not RC-Astro's"
            }
        };
        match (&options.tools.rc_astro, problem) {
            (None, _) if !options.work.takes_rc_astro() => {
                tracing::info!("--work leaves out every RC-Astro tool; {then}")
            }
            (None, _) if psf_guard_workers::remote_work::rc_astro::turned_off() => {
                tracing::info!("PSF_GUARD_RC_ASTRO=off leaves out rc-astro; {then}")
            }
            (None, _) => tracing::warn!(
                "rc-astro was not found here (looked in {}); {then}. Give its path with \
                 --rc-astro, the rc_astro key of the worker's settings file, or \
                 PSF_GUARD_RC_ASTRO",
                psf_guard_workers::remote_work::rc_astro::searched_places()
            ),
            (Some(_), Some(problem)) => {
                tracing::warn!("rc-astro could not be read ({problem}); {then}")
            }
            (Some(_), None) => tracing::info!("--work leaves out every RC-Astro tool; {then}"),
        }
    } else {
        for schema in &offers.rc_astro {
            tracing::info!(
                "Accepts {} {}{}",
                schema.name,
                schema.cli_version,
                if schema.licensed {
                    ""
                } else {
                    " (not licensed)"
                }
            );
        }
    }
    for model in psf_guard_workers::remote_work::noise_model::Model::IN_PSF_GUARD {
        let noun = model.noun();
        let offer = offers
            .steps
            .iter()
            .find(|offer| offer.provider == model.tool());
        match (offer, &options.tools.seiza_models) {
            (Some(offer), _) => tracing::info!(
                "Accepts the {noun} {}",
                psf_guard_workers::remote_work::noise_model::display_version(
                    &offer.schema.cli_version
                )
            ),
            (None, Some(engine)) if options.work.takes_model(model) => {
                let engine = Arc::clone(engine);
                let missing =
                    tokio::task::spawn_blocking(move || engine.identity(model).err()).await?;
                let download = match model {
                    psf_guard_workers::remote_work::noise_model::Model::Noise => {
                        "psf-guard noise-model download"
                    }
                    psf_guard_workers::remote_work::noise_model::Model::Sharpen => {
                        "psf-guard noise-model download --sharpen-model"
                    }
                    // A worker does not run the star removal model.
                    psf_guard_workers::remote_work::noise_model::Model::Starless => continue,
                };
                tracing::info!(
                    "This worker does not run the {noun}: {}. Run `{download}` on this \
                     computer, then restart the worker",
                    missing.unwrap_or_else(|| "it is not installed".into())
                );
            }
            (None, _) => {}
        }
    }
    let registration = Registration {
        protocol: PROTOCOL_VERSION,
        name: options.name.clone(),
        version: env!("CARGO_PKG_VERSION").into(),
        offers,
        files: options.files.clone(),
    };
    let control = options.control.clone();
    control.update(|status| {
        status.server = options.server.clone();
        status.name = options.name.clone();
        status.connection = control::Connection::Connecting;
    });
    let mut options = Some(options);
    let mut client = Some(client);
    let mut backoff = Duration::from_secs(1);
    loop {
        let registering = client.as_ref().expect("the client is idle");
        let registered = tokio::select! {
            () = &mut shutdown => return Ok(()),
            registered = registering.register(&registration) => registered,
        };
        let registered = match registered {
            Ok(registered) => registered,
            Err(ClientError::Denied(message)) => anyhow::bail!(message),
            Err(error) => {
                tracing::warn!("{error}; trying again in {}s", backoff.as_secs());
                control.update(|status| {
                    status.connection = control::Connection::Connecting;
                    status.problem = Some(error.to_string());
                });
                tokio::select! {
                    () = &mut shutdown => return Ok(()),
                    () = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        let joined_at = std::time::Instant::now();
        control.update(|status| {
            status.connection = control::Connection::Connected;
            status.problem = None;
        });
        let settings = options.as_ref().expect("the options are idle");
        tracing::info!(
            "Joined {} as {}, running up to {} task(s) at once",
            settings.server,
            registration.name,
            settings.slots
        );
        if let Some(probe) = &registered.probe {
            let answer = answer_probe(&settings.files.maps, &probe.path, &probe.reply_path).await;
            match registering.answer_probe(&registered.session, &answer).await {
                Ok(ProbeResult { shared: true, .. }) => tracing::info!(
                    "Shared storage: this worker reads and writes task files in the server's shared folder"
                ),
                Ok(ProbeResult { reason, .. }) => tracing::warn!(
                    "Shared storage is off: {}. Task files transfer through the server.",
                    reason.unwrap_or_else(|| "the server's shared folder is not visible here".into())
                ),
                Err(error) => tracing::warn!("The shared storage check failed: {error}"),
            }
        }
        let joined = Arc::new(Joined {
            client: client.take().expect("the client is idle"),
            options: options.take().expect("the options are idle"),
            session: registered.session,
            poll: Duration::from_secs(registered.poll_seconds),
            heartbeat: Duration::from_secs((registered.lease_seconds / 6).max(1)),
        });
        let (stopping, stop_receiver) = tokio::sync::watch::channel(false);
        let mut slots = tokio::task::JoinSet::new();
        for _ in 0..joined.options.slots {
            slots.spawn(run_slot(Arc::clone(&joined), stop_receiver.clone()));
        }
        // Side requests are answered on a connection of their own, so a
        // worker with every slot busy still answers one.
        let side = tokio::spawn(answer_side_requests(
            Arc::clone(&joined),
            stop_receiver.clone(),
        ));
        let mut shutting_down = false;
        let mut ended = None;
        loop {
            tokio::select! {
                () = &mut shutdown, if !shutting_down => {
                    tracing::info!("Stopping: running tasks stop, and the server queues them again");
                    shutting_down = true;
                    stopping.send_replace(true);
                }
                slot = slots.join_next() => match slot {
                    None => break,
                    Some(Ok(SlotEnd::Stopped)) => {}
                    Some(Ok(end)) => {
                        stopping.send_replace(true);
                        if !matches!(ended, Some(SlotEnd::Denied(_))) {
                            ended = Some(end);
                        }
                    }
                    Some(Err(error)) => tracing::error!("A worker slot stopped unexpectedly: {error}"),
                },
            }
        }
        side.abort();
        let _ = side.await;
        let joined = Arc::into_inner(joined).expect("every slot has ended");
        if shutting_down {
            joined.client.leave(&joined.session).await;
            return Ok(());
        }
        match ended {
            Some(SlotEnd::Denied(message)) => anyhow::bail!(message),
            _ if joined_at.elapsed() >= STEADY_SESSION => {
                backoff = Duration::from_secs(1);
                tracing::warn!("The server forgot this worker; joining again");
                control.update(|status| status.connection = control::Connection::Connecting);
            }
            _ => {
                tracing::warn!(
                    "The server forgot this worker soon after it joined. Another worker may use \
                     the same token and name; joining again in {}s",
                    backoff.as_secs()
                );
                control.update(|status| status.connection = control::Connection::Connecting);
                tokio::select! {
                    () = &mut shutdown => return Ok(()),
                    () = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }
        client = Some(joined.client);
        options = Some(joined.options);
    }
}

/// Answer the server's side requests until the worker stops or the server
/// has no such route. A server from before side requests answers `404`,
/// as a server that forgot the session does; either way this ends, and a
/// worker that joins again starts it anew.
async fn answer_side_requests(
    joined: Arc<Joined>,
    mut stopping: tokio::sync::watch::Receiver<bool>,
) {
    use psf_guard_workers::remote_work::protocol::{SideAnswer, SideKind};
    let refused = |error: String| SideAnswer {
        result: serde_json::Value::Null,
        error: Some(error),
    };
    let mut backoff = Duration::from_secs(1);
    loop {
        if *stopping.borrow() {
            return;
        }
        let asked = tokio::select! {
            _ = stopping.changed() => return,
            asked = joined.client.side_request(&joined.session, joined.poll) => asked,
        };
        let request = match asked {
            Ok(Some(request)) => request,
            Ok(None) => {
                backoff = Duration::from_secs(1);
                continue;
            }
            Err(ClientError::UnknownSession | ClientError::Denied(_)) => return,
            Err(_) => {
                tokio::select! {
                    _ = stopping.changed() => return,
                    () = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        let answer = match request.kind {
            SideKind::RcAstroLicense => match joined.options.tools.rc_astro.clone() {
                Some(cli) => {
                    tracing::info!("Checking the RC-Astro license, as the server asked");
                    let checked = tokio::task::spawn_blocking(move || {
                        psf_guard_workers::remote_work::rc_astro::check_license(
                            &cli,
                            psf_guard_workers::remote_work::rc_astro::LICENSE_CHECK_LIMIT,
                            &|| false,
                        )
                    })
                    .await;
                    match checked.map(serde_json::to_value) {
                        Ok(Ok(result)) => SideAnswer {
                            result,
                            error: None,
                        },
                        Ok(Err(error)) => refused(error.to_string()),
                        Err(error) => refused(format!("the check stopped unexpectedly: {error}")),
                    }
                }
                None => refused("rc-astro is not installed on this worker".into()),
            },
            SideKind::Unknown => {
                refused("this worker's PSF Guard does not know that request".into())
            }
        };
        if let Err(error) = joined
            .client
            .side_answer(&joined.session, &request.id, &answer)
            .await
        {
            tracing::warn!("The answer to the server's request was not delivered: {error}");
        }
    }
}

/// One slot: claim a task, run it, and claim the next, until the worker
/// stops or the server forgets the session.
async fn run_slot(
    joined: Arc<Joined>,
    mut stopping: tokio::sync::watch::Receiver<bool>,
) -> SlotEnd {
    let mut backoff = Duration::from_secs(1);
    let mut paused = joined.options.control.paused();
    loop {
        if *stopping.borrow() {
            return SlotEnd::Stopped;
        }
        // While paused, take no new task.
        if *paused.borrow_and_update() {
            tokio::select! {
                _ = stopping.changed() => return SlotEnd::Stopped,
                _ = paused.wait_for(|paused| !*paused) => {}
            }
            continue;
        }
        let claimed = tokio::select! {
            _ = stopping.changed() => return SlotEnd::Stopped,
            claimed = joined.client.claim(&joined.session, joined.poll) => claimed,
        };
        // A claim the server answered means the worker is connected again.
        if claimed.is_ok() {
            joined.options.control.update(|status| {
                status.connection = control::Connection::Connected;
                status.problem = None;
            });
        }
        match claimed {
            Ok(None) => {}
            Ok(Some(assignment)) => match run_task(&joined, &assignment, stopping.clone()).await {
                Ok(()) => {}
                Err(ClientError::Stopping) => return SlotEnd::Stopped,
                Err(ClientError::UnknownSession) => return SlotEnd::Rejoin,
                Err(ClientError::Denied(message)) => return SlotEnd::Denied(message),
                Err(_) => {}
            },
            Err(ClientError::Denied(message)) => return SlotEnd::Denied(message),
            Err(ClientError::UnknownSession) => return SlotEnd::Rejoin,
            Err(error) => {
                tracing::warn!("{error}; trying again in {}s", backoff.as_secs());
                joined.options.control.update(|status| {
                    status.connection = control::Connection::Connecting;
                    status.problem = Some(error.to_string());
                });
                tokio::select! {
                    _ = stopping.changed() => return SlotEnd::Stopped,
                    () = tokio::time::sleep(backoff) => {}
                }
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        }
        backoff = Duration::from_secs(1);
    }
}

/// A request that did not reach the server.
fn unreachable(error: reqwest::Error) -> ClientError {
    ClientError::Other(format!("The server could not be reached: {error}"))
}

/// Read the probe through the maps, and write the same bytes to the reply.
async fn answer_probe(maps: &[PathMap], probe: &str, reply: &str) -> ProbeAnswer {
    let (probe, reply) = (map_path(maps, probe), map_path(maps, reply));
    tokio::task::spawn_blocking(move || {
        let (Some(probe), Some(reply)) = (probe, reply) else {
            return ProbeAnswer {
                digest: None,
                problem: Some("no --map reaches the server's shared folder".into()),
            };
        };
        let content = match std::fs::read(&probe) {
            Ok(content) => content,
            Err(error) => {
                return ProbeAnswer {
                    digest: None,
                    problem: Some(format!(
                        "{} could not be read here: {error}",
                        probe.display()
                    )),
                }
            }
        };
        if let Err(error) = std::fs::write(&reply, &content) {
            return ProbeAnswer {
                digest: None,
                problem: Some(format!(
                    "{} could not be written here: {error}",
                    reply.display()
                )),
            };
        }
        use sha2::{Digest, Sha256};
        ProbeAnswer {
            digest: Some(psf_guard_workers::remote_work::hex(&Sha256::digest(
                &content,
            ))),
            problem: None,
        }
    })
    .await
    .unwrap_or_else(|error| ProbeAnswer {
        digest: None,
        problem: Some(error.to_string()),
    })
}

/// Refuse a task whose id or file names could reach outside this worker's
/// folder: the id must be a task id the server minted, and each name a
/// plain file name.
fn check_assignment(assignment: &Assignment) -> Result<(), String> {
    let minted =
        uuid::Uuid::parse_str(&assignment.task).is_ok_and(|id| id.to_string() == assignment.task);
    if !minted {
        return Err(format!("The task id {:?} is not valid", assignment.task));
    }
    let names = assignment
        .inputs
        .iter()
        .map(|input| &input.name)
        .chain(assignment.outputs.iter().map(|output| &output.name));
    for name in names {
        if !valid_file_name(name) {
            return Err(format!("The task file name {name:?} is not valid"));
        }
    }
    Ok(())
}

/// Run one task and answer for it. Returns how the task ended when the
/// slot cannot go on: the worker is stopping, or the server forgot the
/// session or refused the token. Other problems are logged and reported.
async fn run_task(
    joined: &Joined,
    assignment: &Assignment,
    stopping: tokio::sync::watch::Receiver<bool>,
) -> Result<(), ClientError> {
    let (client, session) = (&joined.client, joined.session.as_str());
    if let Err(problem) = check_assignment(assignment) {
        tracing::warn!("Refused a task: {problem}");
        let _ = client.fail(session, assignment, problem.into()).await;
        return Ok(());
    }
    tracing::info!(task = assignment.task, "Running {}", assignment.label);
    let _listed = joined
        .options
        .control
        .task(&assignment.task, &assignment.label);
    let scratch = joined.options.work_dir.join(&assignment.task);
    let outcome = run_task_in(joined, assignment, stopping, &scratch).await;
    let _ = tokio::fs::remove_dir_all(&scratch).await;
    match outcome {
        Ok(()) => {
            tracing::info!(task = assignment.task, "Finished {}", assignment.label);
            Ok(())
        }
        Err(ClientError::NotCurrent) => {
            tracing::info!(
                task = assignment.task,
                "Dropped {}: it was stopped, or went to another worker",
                assignment.label
            );
            Ok(())
        }
        Err(
            ended @ (ClientError::Stopping | ClientError::UnknownSession | ClientError::Denied(_)),
        ) => Err(ended),
        Err(error) => {
            tracing::warn!(
                task = assignment.task,
                "{} failed: {error}",
                assignment.label
            );
            let failure = match error {
                ClientError::Task(failure) => failure,
                other => other.to_string().into(),
            };
            let _ = client.fail(session, assignment, failure).await;
            Ok(())
        }
    }
}

/// Reports progress while a task's work runs, which renews its lease, and
/// stops the work when the server or the worker says to.
struct Heartbeat<'a> {
    joined: &'a Joined,
    assignment: &'a Assignment,
    beat: tokio::time::Interval,
    fraction: tokio::sync::watch::Receiver<f32>,
    outbox: Outbox,
    stopping: tokio::sync::watch::Receiver<bool>,
    /// Stops the task's work at its next checkpoint.
    work_stop: Stop,
}

/// Events a running task reported that the server has not acknowledged,
/// numbered from 0 over the whole task, and the newest running image not
/// yet sent.
#[derive(Clone, Default)]
struct Outbox(Arc<std::sync::Mutex<OutboxState>>);

#[derive(Default)]
struct OutboxState {
    /// The number of `events[0]`.
    first: u64,
    events: Vec<serde_json::Value>,
    /// The newest running image not yet sent.
    preview: Option<PendingImage>,
}

/// A running image, and how many events the task had reported when it was
/// rendered: the server must have those first.
struct PendingImage {
    png: Vec<u8>,
    frames: u32,
    after_events: u64,
}

impl Outbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, OutboxState> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn push(&self, event: serde_json::Value) {
        self.lock().events.push(event);
    }

    /// The events to send, at most [`EVENTS_PER_REPORT`], and the number of
    /// the first.
    fn pending(&self) -> (u64, Vec<serde_json::Value>) {
        let state = self.lock();
        (
            state.first,
            state
                .events
                .iter()
                .take(EVENTS_PER_REPORT)
                .cloned()
                .collect(),
        )
    }

    fn is_empty(&self) -> bool {
        self.lock().events.is_empty()
    }

    /// The newest running image, once the server has acknowledged the
    /// events reported before it.
    fn take_preview(&self) -> Option<PendingImage> {
        let mut state = self.lock();
        let first = state.first;
        state.preview.take_if(|image| image.after_events <= first)
    }

    /// Forget the events the server has.
    fn acknowledge(&self, received: u64) {
        let mut state = self.lock();
        let done = received
            .saturating_sub(state.first)
            .min(state.events.len() as u64);
        state.events.drain(..done as usize);
        state.first += done;
    }
}

/// A task's progress and events, as the worker's heartbeat sends them.
struct WorkerReport {
    fraction: tokio::sync::watch::Sender<f32>,
    outbox: Outbox,
}

impl psf_guard_workers::remote_work::TaskReport for WorkerReport {
    fn fraction(&mut self, done: f32) {
        self.fraction.send_replace(done);
    }

    fn event(&mut self, event: serde_json::Value) {
        self.outbox.push(event);
    }

    fn preview(&mut self, png: Vec<u8>, frames: u32) {
        let mut state = self.outbox.lock();
        let after_events = state.first + state.events.len() as u64;
        state.preview = Some(PendingImage {
            png,
            frames,
            after_events,
        });
    }
}

impl Heartbeat<'_> {
    /// Run `work` while reporting progress. Returns the reason the work
    /// must end early, dropping `work`, when the task was stopped or went to
    /// another worker, the server forgot the session or refused the token,
    /// or the worker is stopping.
    async fn during<T>(
        &mut self,
        work: impl Future<Output = Result<T, ClientError>>,
    ) -> Result<T, ClientError> {
        tokio::pin!(work);
        loop {
            if *self.stopping.borrow() {
                return Err(ClientError::Stopping);
            }
            tokio::select! {
                done = &mut work => return done,
                _ = self.stopping.changed() => return Err(ClientError::Stopping),
                _ = self.beat.tick() => self.report().await?,
            }
        }
    }

    /// Send how far the task got and the events not yet acknowledged.
    async fn report(&mut self) -> Result<(), ClientError> {
        let (first_event, events) = self.outbox.pending();
        let fraction = *self.fraction.borrow();
        self.joined.options.control.update(|status| {
            if let Some(task) = status
                .tasks
                .iter_mut()
                .find(|task| task.id == self.assignment.task)
            {
                task.fraction = fraction.clamp(0.0, 1.0);
            }
        });
        let progress = Progress {
            fraction,
            events,
            first_event,
        };
        match self
            .joined
            .client
            .progress(&self.joined.session, self.assignment, &progress)
            .await
        {
            Ok(reply) if reply.stop => Err(ClientError::NotCurrent),
            Ok(reply) => {
                self.outbox.acknowledge(reply.events_received);
                if reply.finish {
                    self.work_stop.request();
                }
                self.send_preview().await;
                Ok(())
            }
            Err(
                error @ (ClientError::NotCurrent
                | ClientError::UnknownSession
                | ClientError::Denied(_)),
            ) => Err(error),
            Err(error) => {
                tracing::warn!("A progress report failed: {error}");
                Ok(())
            }
        }
    }

    /// Send the newest running image, once the server has the events
    /// reported before it. One that cannot be sent is dropped; the next
    /// replaces it.
    async fn send_preview(&mut self) {
        if let Some(image) = self.outbox.take_preview()
            && let Err(error) = self
                .joined
                .client
                .preview(
                    &self.joined.session,
                    self.assignment,
                    image.png,
                    image.frames,
                )
                .await
        {
            tracing::debug!("A running image could not be sent: {error}");
        }
    }

    /// Send every event still waiting, so the server has them all before
    /// the task completes, and then the last running image, which the card
    /// shows while the outputs upload. A short outage is waited out.
    async fn flush(&mut self) -> Result<(), ClientError> {
        let deadline = tokio::time::Instant::now() + FLUSH_LIMIT;
        while !self.outbox.is_empty() {
            let before = self.outbox.pending().0;
            self.report().await?;
            if self.outbox.pending().0 == before {
                if tokio::time::Instant::now() >= deadline {
                    return Err(ClientError::Other(
                        "The server did not take the task's last events".into(),
                    ));
                }
                tokio::time::sleep(EVENT_INTERVAL).await;
            }
        }
        self.send_preview().await;
        Ok(())
    }
}

async fn run_task_in(
    joined: &Joined,
    assignment: &Assignment,
    stopping: tokio::sync::watch::Receiver<bool>,
    scratch: &Path,
) -> Result<(), ClientError> {
    let (client, session, options) = (&joined.client, joined.session.as_str(), &joined.options);
    let local_error = |error: std::io::Error| ClientError::Other(error.to_string());
    let (fraction_sender, fraction) = tokio::sync::watch::channel(0.0f32);
    let outbox = Outbox::default();
    let stop = Stop::new();
    // Often enough that a build's card follows the worker's frames. A slow
    // report or image delays the next beat rather than bunching the ones
    // it missed.
    let mut beat = tokio::time::interval(joined.heartbeat.min(EVENT_INTERVAL));
    beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut heartbeat = Heartbeat {
        joined,
        assignment,
        beat,
        fraction,
        outbox: outbox.clone(),
        stopping,
        work_stop: stop.clone(),
    };
    tokio::fs::create_dir_all(scratch)
        .await
        .map_err(local_error)?;
    let maps = &options.files.maps;
    let mut inputs = BTreeMap::new();
    for input in &assignment.inputs {
        let shared = input
            .path
            .as_deref()
            .and_then(|path| map_path(maps, path))
            .filter(|path| {
                std::fs::metadata(path).is_ok_and(|metadata| metadata.len() == input.size)
            });
        let path = match shared {
            Some(path) => path,
            None => {
                // Asked to finish before the work began, there is nothing
                // to hand back. The task fails at once, and the server keeps
                // what it had.
                if heartbeat.work_stop.requested() {
                    return Err(ClientError::Other(
                        "The task was stopped before its work began".into(),
                    ));
                }
                let to = scratch.join(&input.name);
                heartbeat
                    .during(client.download(session, assignment, &input.name, &to))
                    .await?;
                to
            }
        };
        inputs.insert(input.name.clone(), path);
    }
    // Outputs go straight into the lease's folder on the server when it is
    // visible here, and are uploaded otherwise.
    let shared_output_dir = assignment
        .outputs
        .iter()
        .find_map(|output| output.path.as_deref())
        .and_then(|path| map_path(maps, path))
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .filter(|dir| dir.is_dir());
    let output_dir = shared_output_dir
        .clone()
        .unwrap_or_else(|| scratch.join("out"));
    tokio::fs::create_dir_all(&output_dir)
        .await
        .map_err(local_error)?;

    let mut executed = {
        let mut report = WorkerReport {
            fraction: fraction_sender,
            outbox,
        };
        let (kind, spec, tools, output_dir, stop, work_dir) = (
            assignment.kind,
            assignment.spec.clone(),
            options.tools.clone(),
            output_dir.clone(),
            stop.clone(),
            scratch.join("work"),
        );
        tokio::task::spawn_blocking(move || {
            psf_guard_workers::remote_work::execute(
                kind,
                spec,
                &work_dir,
                psf_guard_workers::remote_work::steps::RunContext {
                    inputs: &inputs,
                    output_dir: &output_dir,
                    tools: &tools,
                    stop: &stop,
                    report: &mut report,
                },
            )
        })
    };
    // Whether the work has ended, so it is not awaited a second time.
    let ended = std::sync::atomic::AtomicBool::new(false);
    let ran = heartbeat
        .during(async {
            let output = (&mut executed).await;
            ended.store(true, std::sync::atomic::Ordering::SeqCst);
            output
                .map_err(|error| {
                    ClientError::Other(format!("The task stopped unexpectedly: {error}"))
                })?
                .map_err(ClientError::Task)
        })
        .await;
    let result = match ran {
        Ok(result) => {
            heartbeat.flush().await?;
            result
        }
        Err(why) => {
            // The tool stops at its next check of the stop; wait for it, so
            // nothing writes to the scratch folder once it is removed.
            if !ended.load(std::sync::atomic::Ordering::SeqCst) {
                stop.request();
                let _ = tokio::time::timeout(TOOL_STOP_LIMIT, &mut executed).await;
            }
            return Err(why);
        }
    };
    let mut written = Vec::new();
    for output in &assignment.outputs {
        let path = output_dir.join(&output.name);
        if !path.exists() {
            continue;
        }
        let digested = path.clone();
        let (sha256, size) = heartbeat
            .during(async {
                tokio::task::spawn_blocking(move || file_digest(&digested))
                    .await
                    .map_err(|error| ClientError::Other(error.to_string()))?
                    .map_err(local_error)
            })
            .await?;
        if shared_output_dir.is_none() {
            heartbeat
                .during(client.upload(session, assignment, &output.name, &path, &sha256))
                .await?;
        }
        written.push(WrittenOutput {
            name: output.name.clone(),
            size,
            sha256,
        });
    }
    // Not under the heartbeat: the server checks the outputs before it
    // answers, and keeps the task while it does.
    client
        .complete(
            session,
            assignment,
            &Completion {
                result,
                outputs: written,
            },
        )
        .await
}

#[cfg(test)]
mod tests;
