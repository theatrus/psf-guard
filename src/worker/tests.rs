//! The worker command against a real server's workers routes. The
//! RC-Astro tests run a stand-in rc-astro, a shell script, so they run on
//! Unix; the rest run everywhere.

use super::*;
use psf_guard_server::state::AppState;
use psf_guard_workers::workers::board::{Board, Timings};
use psf_guard_workers::workers::{tokens, Workers};
#[cfg(unix)]
use seiza_stacking::LinearImage;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct Server {
    state: Arc<AppState>,
    address: String,
    secret: String,
    /// Inputs downloaded and outputs uploaded over HTTP.
    transfers: Arc<AtomicUsize>,
    /// The server's exchange folder, removed with the server. Only the
    /// shared-folder RC-Astro tests, which run on Unix, read its path.
    #[cfg_attr(not(unix), allow(dead_code))]
    exchange: tempfile::TempDir,
}

async fn server() -> Server {
    server_with_slow_inputs(Duration::ZERO).await
}

/// A server whose input downloads start only after `delay`, as on a slow
/// link.
async fn server_with_slow_inputs(delay: Duration) -> Server {
    let exchange = tempfile::tempdir().unwrap();
    let mut state = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    state.jobs.workers = Workers::with_board(Board::with_timings(
        exchange.path().to_path_buf(),
        Timings {
            lease: Duration::from_secs(3),
            no_worker_grace: Duration::from_secs(10),
        },
    ));
    let (secret, record) = tokens::mint("test").unwrap();
    state.jobs.workers.configure(
        psf_guard_core::db_registry::RemoteWorkerSettings {
            tokens: vec![record],
            ..Default::default()
        },
        exchange.path().to_path_buf(),
    );
    let state = Arc::new(state);
    let transfers = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&transfers);
    let router = axum::Router::new()
        .nest(
            "/api/workers/v1",
            psf_guard_workers::workers::routes::worker_routes::<AppState>(),
        )
        .layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let counted = Arc::clone(&counted);
                async move {
                    let path = request.uri().path();
                    if path.contains("/inputs/") || path.contains("/outputs/") {
                        counted.fetch_add(1, Ordering::SeqCst);
                    }
                    if path.contains("/inputs/") {
                        tokio::time::sleep(delay).await;
                    }
                    next.run(request).await
                }
            },
        ))
        .with_state(Arc::clone(&state));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    Server {
        state,
        address,
        secret,
        transfers,
        exchange,
    }
}

/// Start a worker against `server`; it stops when the sender is dropped.
fn start_worker(
    server: &Server,
    files: FileAccess,
    work_dir: &Path,
) -> (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
) {
    start_worker_taking(server, files, work_dir, WorkChoice::default())
}

/// Start a worker that takes only `work`.
fn start_worker_taking(
    server: &Server,
    files: FileAccess,
    work_dir: &Path,
    work: WorkChoice,
) -> (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
) {
    start_controlled_worker(server, files, work_dir, work, WorkerControl::default())
}

/// Start a worker whose status and pause are `control`'s.
fn start_controlled_worker(
    server: &Server,
    files: FileAccess,
    work_dir: &Path,
    work: WorkChoice,
    control: WorkerControl,
) -> (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
) {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let options = WorkerOptions {
        server: server.address.clone(),
        token: server.secret.clone(),
        name: "test-worker".into(),
        files,
        work_dir: work_dir.to_path_buf(),
        tools: LocalTools {
            rc_astro: psf_guard_workers::remote_work::rc_astro::locate(None),
            slots: 1,
            stack_channel: Some(psf_guard_stack_preview::remote_channel::execute),
            ..Default::default()
        },
        work,
        slots: 1,
        control,
    };
    let handle = tokio::spawn(serve(options, async {
        let _ = stopped.await;
    }));
    (stop, handle)
}

async fn eventually(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} did not happen");
}

fn connected(server: &Server) -> Option<psf_guard_workers::workers::board::SessionSummary> {
    server
        .state
        .jobs
        .workers
        .board
        .summary()
        .0
        .into_iter()
        .find(|worker| worker.name == "test-worker" && worker.connected)
}

#[cfg(unix)]
fn noise_x() -> seiza_stacking::ExternalToolSchema {
    let cli = psf_guard_workers::remote_work::rc_astro::locate(None).unwrap();
    psf_guard_workers::remote_work::rc_astro::probe(&cli)
        .0
        .into_iter()
        .find(|schema| schema.key == "nxt")
        .unwrap()
}

#[cfg(unix)]
fn request() -> seiza_stacking::ExternalToolRequest {
    seiza_stacking::ExternalToolRequest {
        tool: "nxt".into(),
        parameters: Default::default(),
        device: None,
    }
}

#[cfg(unix)]
fn image() -> LinearImage {
    LinearImage::new(
        4,
        2,
        1,
        vec![10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0],
    )
    .unwrap()
}

/// Run NoiseXTerminator on the board, as the server's processing would.
#[cfg(unix)]
async fn run_step(
    server: &Server,
    cancel: Option<seiza_stacking::CancelSignal>,
) -> (
    Result<seiza_stacking::ProcessedStackImage, String>,
    Vec<Option<String>>,
) {
    run_step_on(server, cancel, image()).await
}

/// Run NoiseXTerminator over `image` on the board.
#[cfg(unix)]
async fn run_step_on(
    server: &Server,
    cancel: Option<seiza_stacking::CancelSignal>,
    image: LinearImage,
) -> (
    Result<seiza_stacking::ProcessedStackImage, String>,
    Vec<Option<String>>,
) {
    let board = Arc::clone(&server.state.jobs.workers.board);
    tokio::task::spawn_blocking(move || {
        let mut heard = Vec::new();
        let ran = psf_guard_workers::workers::rc_astro::run_on_board(
            &board,
            true,
            psf_guard_workers::workers::rc_astro::ToolStep {
                schema: &noise_x(),
                request: &request(),
                image: &image,
                headers: &[],
            },
            cancel.as_ref(),
            &mut |_, worker| heard.push(worker.map(str::to_string)),
        );
        (ran, heard)
    })
    .await
    .unwrap()
}

#[cfg(unix)]
fn assert_same_pixels(processed: &LinearImage) {
    for (got, sent) in processed.data.iter().zip(&image().data) {
        assert!((got - sent).abs() < 1e-2, "{got} != {sent}");
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_worker_downloads_the_input_and_uploads_the_result() {
    let tool = psf_guard_stack_preview::rc_astro::test_tool::install(false);
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    let (stop, worker) = start_worker(&server, FileAccess::default(), work.path());
    eventually("the worker connects", || connected(&server).is_some()).await;
    let summary = connected(&server).unwrap();
    assert_eq!(summary.rc_astro.len(), 3, "{:?}", summary.rc_astro);
    assert!(!summary.exchange_shared);

    let (ran, heard) = run_step(&server, None).await;
    let processed = ran.unwrap();
    assert_same_pixels(&processed.image);
    assert!(heard.contains(&Some("test-worker".into())), "{heard:?}");
    assert_eq!(tool.invocations(), 1);
    // One download and one upload.
    assert_eq!(server.transfers.load(Ordering::SeqCst), 2);
    eventually("the worker clears its scratch folder", || {
        std::fs::read_dir(work.path()).is_ok_and(|mut entries| entries.next().is_none())
    })
    .await;

    drop(stop);
    worker.await.unwrap().unwrap();
    eventually("the worker leaves", || connected(&server).is_none()).await;
}

/// A person asks one worker for RC-Astro's account status. The check is a
/// tracked job: the request returns at once, the worker answers on its side
/// connection though its one slot is busy, and nothing it runs is stopped.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_busy_worker_answers_a_license_check_only_when_asked() {
    use tower::ServiceExt as _;
    // A holding tool: a step stays in the worker's one slot until released.
    let tool = psf_guard_stack_preview::rc_astro::test_tool::install(true);
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    let (stop, worker) = start_worker(&server, FileAccess::default(), work.path());
    eventually("the worker connects", || connected(&server).is_some()).await;
    let row = connected(&server).unwrap();
    assert!(row.license_check);
    assert!(row
        .rc_astro_path
        .as_deref()
        .is_some_and(|path| path.ends_with("rc-astro")));
    assert_eq!(row.rc_astro_tools.len(), 3);
    assert!(row.rc_astro_tools.iter().all(|found| found.licensed));
    // Connecting and listing made no online check.
    assert_eq!(tool.license_calls(), 0);

    let call = |method: &'static str, path: String, body: serde_json::Value| {
        let app = psf_guard_server::api_router(Arc::clone(&server.state));
        async move {
            let response = app
                .oneshot(
                    axum::http::Request::builder()
                        .method(method)
                        .uri(path)
                        .header("content-type", "application/json")
                        .body(axum::body::Body::from(body.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default(),
            )
        }
    };
    let start = |worker: Option<&str>| {
        call(
            "POST",
            "/tools/rc-astro/license-check".into(),
            match worker {
                Some(session) => serde_json::json!({ "worker": session }),
                None => serde_json::json!({}),
            },
        )
    };
    let ended = |key: String| {
        let call = &call;
        async move {
            for _ in 0..400 {
                let (status, body) = call(
                    "GET",
                    format!("/tools/rc-astro/license-check/{key}"),
                    serde_json::json!({}),
                )
                .await;
                assert_eq!(status, axum::http::StatusCode::OK, "{body}");
                if body["data"]["running"] == false {
                    return body["data"].clone();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            panic!("the check did not end");
        }
    };

    // A worker's check is for the people who run the server.
    let (status, _) = start(Some(&row.session)).await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
    server.state.access.set_database_management(true);
    let (status, body) = start(Some("no-such-session")).await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "That worker is not connected");
    assert_eq!(tool.license_calls(), 0);

    // Fill the worker's one slot with a step that holds.
    let running = tokio::spawn({
        let board = Arc::clone(&server.state.jobs.workers.board);
        async move {
            tokio::task::spawn_blocking(move || {
                psf_guard_workers::workers::rc_astro::run_on_board(
                    &board,
                    false,
                    psf_guard_workers::workers::rc_astro::ToolStep {
                        schema: &noise_x(),
                        request: &request(),
                        image: &image(),
                        headers: &[],
                    },
                    None,
                    &mut |_, _| {},
                )
            })
            .await
            .unwrap()
        }
    });
    eventually("the step starts on the worker", || tool.invocations() == 1).await;

    // The request returns at once with a running check, and a second click
    // joins it rather than asking RC-Astro again. The check is held until
    // both clicks are in: a worker that answered between them would end
    // the first check, and the second click would rightly start another.
    tool.hold_license();
    let (status, started) = start(Some(&row.session)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{started}");
    assert_eq!(started["data"]["computer"], "test-worker");
    assert_eq!(started["data"]["running"], true);
    let key = started["data"]["key"].as_str().unwrap().to_string();
    let (_, again) = start(Some(&row.session)).await;
    assert_eq!(again["data"]["key"], key.as_str());
    assert_eq!(again["data"]["running"], true);
    tool.release_license();
    // The job line has its row, with no result in it.
    if started["data"]["running"] == true {
        let rows = server.state.jobs.workers.license_checks.running();
        assert!(rows.iter().all(|row| row.computer == "test-worker"));
    }
    let done = ended(key.clone()).await;
    assert_eq!(done["check"]["cli_version"], "9.9.9-test");
    assert_eq!(done["check"]["report"]["computer"], "ann@stand-in");
    assert_eq!(done["check"]["report"]["account_email"], "user@example.com");
    assert_eq!(
        done["check"]["report"]["products"][0]["message"],
        "Permanent license through ML4"
    );
    assert_eq!(tool.license_calls(), 1);
    // The step in the worker's slot was not stopped for it, and is still
    // the one run.
    assert!(!running.is_finished());
    assert_eq!(tool.invocations(), 1);
    tool.release();
    running.await.unwrap().unwrap();

    // Offline, the worker sends RC-Astro's own error and no report.
    tool.go_offline();
    let (_, started) = start(Some(&row.session)).await;
    let done = ended(started["data"]["key"].as_str().unwrap().to_string()).await;
    assert!(done["check"]["report"].is_null());
    assert_eq!(
        done["check"]["error"],
        "Could not reach the RC-Astro license server"
    );
    assert!(done["check"]["failure"].is_null());
    assert_eq!(tool.license_calls(), 2);

    // This server's own check runs the same command here.
    let (status, started) = start(None).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{started}");
    assert_eq!(started["data"]["computer"], "this server");
    let done = ended(started["data"]["key"].as_str().unwrap().to_string()).await;
    assert_eq!(
        done["check"]["error"],
        "Could not reach the RC-Astro license server"
    );
    assert_eq!(tool.license_calls(), 3);
    let (status, _) = call(
        "GET",
        "/tools/rc-astro/license-check/nothing".into(),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND);

    drop(stop);
    worker.await.unwrap().unwrap();
    eventually("the worker leaves", || connected(&server).is_none()).await;
}

/// An output larger than axum's default 2 MB body limit reaches the server.
/// This catches the route switching to an extractor such as `Bytes` under
/// that default; it cannot tell whether a raised limit reads the body into
/// memory.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_large_output_streams_to_the_server() {
    let _tool = psf_guard_stack_preview::rc_astro::test_tool::install(false);
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    let (stop, worker) = start_worker(&server, FileAccess::default(), work.path());
    eventually("the worker connects", || connected(&server).is_some()).await;
    // 1200 × 1000 32-bit pixels: 4.8 MB.
    let large = LinearImage::new(
        1200,
        1000,
        1,
        (0..1_200_000).map(|i| (i % 997) as f32).collect(),
    )
    .unwrap();
    let (ran, _) = run_step_on(&server, None, large.clone()).await;
    let processed = ran.unwrap();
    assert_eq!(
        (processed.image.width, processed.image.height),
        (1200, 1000)
    );
    assert!(processed
        .image
        .data
        .iter()
        .zip(&large.data)
        .all(|(got, sent)| (got - sent).abs() < 1e-2));
    drop(stop);
    worker.await.unwrap().unwrap();
}

/// A stand-in proxy under `/psfguard` that refuses any body over 1 MB from
/// its length alone, as nginx does. With `drain`, it reads and drops the rest
/// of the body before it answers, as nginx does for a while; without, it
/// answers at once and closes the connection.
async fn refusing_proxy(drain: bool) -> String {
    use axum::response::IntoResponse;
    let proxy = axum::Router::new().fallback(move |request: axum::extract::Request| async move {
        let length = request
            .headers()
            .get(axum::http::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
            .unwrap_or(0);
        if drain {
            let _ = axum::body::to_bytes(request.into_body(), usize::MAX).await;
        }
        if length > 1_000_000 {
            (
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                axum::response::Html("<html><h1>413 Request Entity Too Large</h1></html>"),
            )
                .into_response()
        } else {
            axum::http::StatusCode::NO_CONTENT.into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/psfguard", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, proxy).await.unwrap();
    });
    address
}

fn upload_assignment() -> Assignment {
    Assignment {
        task: "task".into(),
        lease: "lease".into(),
        kind: psf_guard_workers::remote_work::protocol::TaskKind::RcAstroStep,
        label: String::new(),
        spec: serde_json::Value::Null,
        inputs: vec![],
        outputs: vec![],
    }
}

/// A proxy's 413 on an upload: the worker says what the proxy refused and
/// which limit to raise, at the path it reaches the server by.
#[tokio::test]
async fn a_proxy_s_413_says_what_to_raise() {
    let client = Client::new(&refusing_proxy(true).await, "token").unwrap();
    let folder = tempfile::tempdir().unwrap();
    let large = folder.path().join("processed.fits");
    std::fs::write(&large, vec![0u8; 2_500_000]).unwrap();
    let error = client
        .upload(
            "session",
            &upload_assignment(),
            "processed.fits",
            &large,
            "00",
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "A proxy in front of the server refused processed.fits (3 MB) as too large \
         (413 Payload Too Large). Raise its upload limit for /psfguard/api/workers/v1/, \
         such as nginx's client_max_body_size."
    );
    // Under the proxy's limit, the upload goes through.
    let small = folder.path().join("stars.fits");
    std::fs::write(&small, vec![0u8; 1000]).unwrap();
    client
        .upload("session", &upload_assignment(), "stars.fits", &small, "00")
        .await
        .unwrap();
}

/// A proxy that closes the connection while the upload is still arriving:
/// whether the worker hears the 413 or only the broken connection, it points
/// to the proxy's limit.
#[tokio::test]
async fn an_upload_a_proxy_cuts_off_points_to_its_limit() {
    let client = Client::new(&refusing_proxy(false).await, "token").unwrap();
    let folder = tempfile::tempdir().unwrap();
    let large = folder.path().join("processed.fits");
    std::fs::write(&large, vec![0u8; 8_000_000]).unwrap();
    let error = client
        .upload(
            "session",
            &upload_assignment(),
            "processed.fits",
            &large,
            "00",
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("The upload of processed.fits (8 MB) broke off: ")
            || error.starts_with("A proxy in front of the server refused processed.fits (8 MB)"),
        "{error}"
    );
    assert!(
        error.ends_with(
            "its upload limit for /psfguard/api/workers/v1/, such as nginx's client_max_body_size."
        ),
        "{error}"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worker_advertises_only_the_tools_its_work_choices_list() {
    let _tool = psf_guard_stack_preview::rc_astro::test_tool::install(false);
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    let (stop, worker) = start_worker_taking(
        &server,
        FileAccess::default(),
        work.path(),
        WorkChoice::parse(&["bxt".into()]).unwrap(),
    );
    eventually("the worker connects", || connected(&server).is_some()).await;
    let summary = connected(&server).unwrap();
    assert_eq!(summary.rc_astro, ["RC-Astro BlurXTerminator 9.9.9-test"]);
    // NoiseXTerminator is not this worker's work: the step waits for another
    // worker and fails when none connects.
    let (ran, _) = run_step(&server, None).await;
    assert_eq!(
        ran.unwrap_err(),
        "No connected worker offers RC-Astro NoiseXTerminator 9.9.9-test"
    );
    drop(stop);
    worker.await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shared_worker_reads_and_writes_through_its_map() {
    let tool = psf_guard_stack_preview::rc_astro::test_tool::install(false);
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    // The worker sees the exchange folder at another path.
    let mount = tempfile::tempdir().unwrap();
    let seen_at = mount.path().join("exchange");
    std::os::unix::fs::symlink(server.exchange.path(), &seen_at).unwrap();
    let files = FileAccess {
        mode: FileMode::Shared,
        maps: vec![PathMap {
            server: server.exchange.path().display().to_string(),
            local: seen_at.display().to_string(),
        }],
    };
    let (stop, worker) = start_worker(&server, files, work.path());
    eventually("the worker shares the exchange folder", || {
        connected(&server).is_some_and(|worker| worker.exchange_shared)
    })
    .await;

    let (ran, _) = run_step(&server, None).await;
    assert_same_pixels(&ran.unwrap().image);
    assert_eq!(tool.invocations(), 1);
    assert_eq!(
        server.transfers.load(Ordering::SeqCst),
        0,
        "no file went through the server"
    );
    drop(stop);
    worker.await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shared_worker_that_cannot_see_the_folder_falls_back_to_the_server() {
    let tool = psf_guard_stack_preview::rc_astro::test_tool::install(false);
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    let files = FileAccess {
        mode: FileMode::Shared,
        maps: vec![PathMap {
            server: server.exchange.path().display().to_string(),
            local: "/nonexistent/psf-guard-exchange".into(),
        }],
    };
    let (stop, worker) = start_worker(&server, files, work.path());
    eventually("the worker connects", || connected(&server).is_some()).await;
    eventually("the probe is answered", || {
        connected(&server).is_some_and(|worker| worker.exchange_problem.is_some())
    })
    .await;

    let (ran, _) = run_step(&server, None).await;
    assert_same_pixels(&ran.unwrap().image);
    assert_eq!(tool.invocations(), 1);
    assert_eq!(server.transfers.load(Ordering::SeqCst), 2);
    drop(stop);
    worker.await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stop_on_the_server_kills_the_tool_on_the_worker() {
    let tool = psf_guard_stack_preview::rc_astro::test_tool::install(true);
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    let (stop, worker) = start_worker(&server, FileAccess::default(), work.path());
    eventually("the worker connects", || connected(&server).is_some()).await;

    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel = {
        let cancelled = Arc::clone(&cancelled);
        seiza_stacking::CancelSignal::new(move || cancelled.load(Ordering::SeqCst))
    };
    let step = {
        let server_board = Arc::clone(&server.state.jobs.workers.board);
        tokio::task::spawn_blocking(move || {
            psf_guard_workers::workers::rc_astro::run_on_board(
                &server_board,
                true,
                psf_guard_workers::workers::rc_astro::ToolStep {
                    schema: &noise_x(),
                    request: &request(),
                    image: &image(),
                    headers: &[],
                },
                Some(&cancel),
                &mut |_, _| {},
            )
        })
    };
    eventually("the tool starts on the worker", || tool.pid().is_some()).await;
    let pid = tool.pid().unwrap();
    cancelled.store(true, Ordering::SeqCst);
    let refused = step.await.unwrap().unwrap_err();
    assert!(refused.contains("was stopped"), "{refused}");
    // The worker hears it at its next report, a second later here.
    eventually("the worker kills the tool", || {
        !std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    })
    .await;
    eventually("the worker is free again", || {
        connected(&server).is_some_and(|worker| worker.running.is_empty())
    })
    .await;
    drop(stop);
    worker.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_with_a_revoked_token_stops_with_the_reason() {
    let server = server().await;
    server.state.jobs.workers.set_tokens(Vec::new());
    let work = tempfile::tempdir().unwrap();
    let (_stop, worker) = start_worker(&server, FileAccess::default(), work.path());
    let error = tokio::time::timeout(Duration::from_secs(20), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("Settings › Workers"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_worker_with_the_same_token_and_name_waits_and_explains_why() {
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    let start = |control: &WorkerControl| {
        start_controlled_worker(
            &server,
            FileAccess::default(),
            work.path(),
            WorkChoice::default(),
            control.clone(),
        )
    };
    let (tray, service) = (WorkerControl::default(), WorkerControl::default());
    let (stop_tray, tray_worker) = start(&tray);
    eventually("the first worker's connection", || {
        tray.status().connection == control::Connection::Connected
    })
    .await;
    let (stop_service, service_worker) = start(&service);
    // The second worker replaces the first, which tries to join again and
    // is refused.
    eventually("a refusal", || tray.status().problem.is_some()).await;
    let problem = tray.status().problem.unwrap();
    assert!(
        problem.contains("Another worker named test-worker is connected with the same token"),
        "{problem}"
    );
    let row = connected(&server).unwrap();
    assert!(row.duplicate);
    // The second one keeps its session while the first keeps trying.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(connected(&server).unwrap().session, row.session);
    assert_eq!(service.status().connection, control::Connection::Connected);
    // Once it stops, the first one takes over.
    drop(stop_service);
    service_worker.await.unwrap().unwrap();
    eventually("the first worker's return", || {
        tray.status().connection == control::Connection::Connected
    })
    .await;
    drop(stop_tray);
    tray_worker.await.unwrap().unwrap();
}

#[test]
fn maps_imply_shared_files_and_must_name_both_sides() {
    let args = |maps: &[&str]| WorkerArgs {
        server: "http://server:3000/".into(),
        token: Some("psfw_x".into()),
        name: Some("n".into()),
        files: WorkerFilesArg::Remote,
        maps: maps.iter().map(|map| map.to_string()).collect(),
        work_dir: None,
        rc_astro: None,
        graxpert: None,
        onnxruntime: None,
        both_engines: false,
        work: Vec::new(),
        slots: 1,
    };
    let remote = options(args(&[])).unwrap();
    assert_eq!(remote.files.mode, FileMode::Remote);
    assert_eq!(remote.server, "http://server:3000");
    let shared = options(args(&["/srv=/mnt"])).unwrap();
    assert_eq!(shared.files.mode, FileMode::Shared);
    assert_eq!(
        shared.files.maps,
        vec![PathMap {
            server: "/srv".into(),
            local: "/mnt".into()
        }]
    );
    assert!(options(args(&["/srv"])).is_err());
    assert!(options(args(&["=/mnt"])).is_err());
}

/// The real rc-astro on a remote worker, over HTTP, in both file modes.
/// Needs a licensed rc-astro on this machine:
/// `cargo test --lib real_rc_astro -- --ignored`.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a licensed rc-astro"]
async fn real_rc_astro_runs_on_a_remote_worker() {
    let cli =
        psf_guard_workers::remote_work::rc_astro::locate(None).expect("rc-astro is installed");
    let schema = psf_guard_workers::remote_work::rc_astro::probe(&cli)
        .0
        .into_iter()
        .find(|schema| schema.key == "nxt" && schema.licensed)
        .expect("NoiseXTerminator is licensed");
    // A 1024×1024 sky: a sloped background, noise and a grid of stars.
    let (width, height) = (1024usize, 1024usize);
    let mut seed = 7u64;
    let mut noise = move || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) as f32 / (1u64 << 31) as f32) - 0.5
    };
    let mut data = vec![0.0f32; width * height];
    for y in 0..height {
        for x in 0..width {
            let mut value = 500.0 + x as f32 * 0.05 + noise() * 40.0;
            let (sx, sy) = ((x % 64) as f32 - 32.0, (y % 64) as f32 - 32.0);
            value += 8000.0 * (-(sx * sx + sy * sy) / 4.0).exp();
            data[y * width + x] = value;
        }
    }
    let image = LinearImage::new(width, height, 1, data).unwrap();
    for files in [
        FileAccess::default(),
        FileAccess {
            mode: FileMode::Shared,
            maps: Vec::new(),
        },
    ] {
        let server = server().await;
        let work = tempfile::tempdir().unwrap();
        let shared = files.mode == FileMode::Shared;
        let (stop, worker) = start_worker(&server, files, work.path());
        eventually("the worker connects", || {
            connected(&server).is_some_and(|worker| !shared || worker.exchange_shared)
        })
        .await;
        let board = Arc::clone(&server.state.jobs.workers.board);
        let (schema, sent) = (schema.clone(), image.clone());
        let started = std::time::Instant::now();
        let processed = tokio::task::spawn_blocking(move || {
            psf_guard_workers::workers::rc_astro::run_on_board(
                &board,
                true,
                psf_guard_workers::workers::rc_astro::ToolStep {
                    schema: &schema,
                    request: &seiza_stacking::ExternalToolRequest {
                        tool: "nxt".into(),
                        parameters: Default::default(),
                        device: None,
                    },
                    image: &sent,
                    headers: &[],
                },
                None,
                &mut |fraction, worker| tracing::info!("{:.0}% on {worker:?}", fraction * 100.0),
            )
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            (processed.image.width, processed.image.height),
            (width, height)
        );
        let spread = |data: &[f32]| {
            let mean = data.iter().sum::<f32>() / data.len() as f32;
            (data.iter().map(|value| (value - mean).powi(2)).sum::<f32>() / data.len() as f32)
                .sqrt()
        };
        // A background patch between stars is quieter after NoiseX.
        let patch = |image: &LinearImage| {
            (480usize..540)
                .flat_map(|y| (480usize..540).map(move |x| (x, y)))
                .filter(|(x, y)| (x % 64).abs_diff(32) > 12 && (y % 64).abs_diff(32) > 12)
                .map(|(x, y)| image.data[y * width + x])
                .collect::<Vec<_>>()
        };
        let (before, after) = (spread(&patch(&image)), spread(&patch(&processed.image)));
        eprintln!(
            "{} files: NoiseX in {:.1}s on {:?}, background spread {before:.1} → {after:.1}, transfers {}",
            if shared { "shared" } else { "remote" },
            started.elapsed().as_secs_f32(),
            processed.device,
            server.transfers.load(Ordering::SeqCst)
        );
        assert!(after < before, "{after} >= {before}");
        assert_eq!(
            server.transfers.load(Ordering::SeqCst),
            if shared { 0 } else { 2 }
        );
        drop(stop);
        worker.await.unwrap().unwrap();
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_download_keeps_its_lease() {
    let tool = psf_guard_stack_preview::rc_astro::test_tool::install(false);
    // The download takes longer than the three-second lease.
    let server = server_with_slow_inputs(Duration::from_secs(5)).await;
    let work = tempfile::tempdir().unwrap();
    let (stop, worker) = start_worker(&server, FileAccess::default(), work.path());
    eventually("the worker connects", || connected(&server).is_some()).await;
    let (ran, _) = run_step(&server, None).await;
    assert_same_pixels(&ran.unwrap().image);
    assert_eq!(tool.invocations(), 1, "the task ran once, under one lease");
    drop(stop);
    worker.await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_the_token_stops_the_running_tool() {
    let tool = psf_guard_stack_preview::rc_astro::test_tool::install(true);
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    let (_stop, worker) = start_worker(&server, FileAccess::default(), work.path());
    eventually("the worker connects", || connected(&server).is_some()).await;
    let board = Arc::clone(&server.state.jobs.workers.board);
    let step = tokio::task::spawn_blocking(move || {
        psf_guard_workers::workers::rc_astro::run_on_board(
            &board,
            true,
            psf_guard_workers::workers::rc_astro::ToolStep {
                schema: &noise_x(),
                request: &request(),
                image: &image(),
                headers: &[],
            },
            None,
            &mut |_, _| {},
        )
    });
    eventually("the tool starts on the worker", || tool.pid().is_some()).await;
    let pid = tool.pid().unwrap();
    server.state.jobs.workers.set_tokens(Vec::new());
    // At its next report the worker learns the token is revoked: it stops
    // the tool and exits with the reason.
    let error = tokio::time::timeout(Duration::from_secs(20), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("Settings › Workers"), "{error}");
    assert!(!std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success());
    drop(step);
}

#[test]
fn a_task_id_or_file_name_that_leaves_the_work_folder_is_refused() {
    use psf_guard_workers::remote_work::protocol::{InputFile, OutputFile, TaskKind};
    let assignment = |task: &str, input: &str, output: &str| Assignment {
        task: task.into(),
        lease: "l".into(),
        kind: TaskKind::RcAstroStep,
        label: "t".into(),
        spec: serde_json::json!({}),
        inputs: vec![InputFile {
            name: input.into(),
            size: 1,
            path: None,
        }],
        outputs: vec![OutputFile {
            name: output.into(),
            required: true,
            path: None,
        }],
    };
    let id = uuid::Uuid::new_v4().to_string();
    assert!(check_assignment(&assignment(&id, "input.fits", "processed.fits")).is_ok());
    for (task, input, output) in [
        ("../../..", "input.fits", "processed.fits"),
        (&id.to_uppercase(), "input.fits", "processed.fits"),
        (&id, "../../.ssh/authorized_keys", "processed.fits"),
        (&id, "input.fits", "/etc/passwd"),
    ] {
        assert!(
            check_assignment(&assignment(task, input, output)).is_err(),
            "{task} {input} {output}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worker_stacks_a_channel_to_the_same_pixels_as_this_server() {
    use psf_guard_stack_preview::remote_channel::testing;
    let frames = tempfile::tempdir().unwrap();
    let group = testing::synthetic_group(frames.path());
    let here = tempfile::tempdir().unwrap();
    let local = {
        let (group, directory) = (group.clone(), here.path().to_path_buf());
        tokio::task::spawn_blocking(move || testing::stack_here(&group, &directory))
            .await
            .unwrap()
    };
    assert_eq!(
        local.dispositions,
        ["reference", "accepted", "accepted", "accepted", "accepted"],
        "{:?}",
        local.notes
    );
    assert_eq!(local.filters.lrgb.as_deref(), Some("chroma"));

    for files in [
        FileAccess::default(),
        FileAccess {
            mode: FileMode::Shared,
            maps: Vec::new(),
        },
    ] {
        let shared = files.mode == FileMode::Shared;
        let server = server().await;
        // Stack builds stay on the server unless Settings › Workers sends
        // them out.
        server.state.jobs.workers.board.set_placement(
            psf_guard_workers::remote_work::protocol::TaskKind::StackChannel,
            psf_guard_core::db_registry::WorkPlacement::WorkersOnly,
        );
        let work = tempfile::tempdir().unwrap();
        let (stop, worker) = start_worker_taking(
            &server,
            files,
            work.path(),
            WorkChoice::parse(&["stack".into()]).unwrap(),
        );
        eventually("the worker connects", || {
            connected(&server).is_some_and(|worker| !shared || worker.exchange_shared)
        })
        .await;
        let there = tempfile::tempdir().unwrap();
        let remote = {
            let (state, group, directory) = (
                Arc::clone(&server.state),
                group.clone(),
                there.path().to_path_buf(),
            );
            tokio::task::spawn_blocking(move || {
                testing::stack_on_worker(&state, &group, &directory)
            })
            .await
            .unwrap()
        };
        assert_eq!(remote.dispositions, local.dispositions);
        assert_eq!(remote.matched_stars, local.matched_stars);
        assert_eq!(remote.pixels, local.pixels, "the same stack, bit for bit");
        // The stack's coverage and rejection maps came back with it.
        let maps = local.maps.as_ref().expect("a stack keeps its maps");
        assert_eq!(maps.accepted_frames, 5);
        let most = maps.coverage.iter().copied().fold(0.0, f32::max);
        assert!(most > 4.0 && most <= 5.0, "{most}");
        assert!(maps.rejected.is_some());
        assert_eq!(remote.maps, local.maps);
        assert!(remote.checkpoint, "the checkpoint came back");
        assert!(
            remote.notes.contains(&"Stacked on test-worker".to_string()),
            "{:?}",
            remote.notes
        );
        // The card showed the worker's running image; the last one went
        // with the final events, before the outputs.
        assert!(
            remote.images.last() == Some(&5) && remote.images.iter().all(|frames| *frames <= 5),
            "{:?}",
            remote.images
        );
        // Every frame went over HTTP in remote mode: five frames, then the
        // stack, its maps and the checkpoint's two halves.
        let transfers = server.transfers.load(Ordering::SeqCst);
        if shared {
            assert_eq!(transfers, 0);
        } else {
            assert!(transfers >= 9, "{transfers}");
        }
        drop(stop);
        worker.await.unwrap().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_keeps_a_running_image_only_from_the_current_lease_and_only_a_png() {
    let server = server().await;
    server.state.jobs.workers.board.set_placement(
        psf_guard_workers::remote_work::protocol::TaskKind::StackChannel,
        psf_guard_core::db_registry::WorkPlacement::WorkersOnly,
    );
    let ticket = server.state.jobs.workers.board.ticket().unwrap();
    ticket
        .submit(psf_guard_workers::workers::NewTask {
            kind: psf_guard_workers::remote_work::protocol::TaskKind::StackChannel,
            label: "Stack".into(),
            person: true,
            needs: psf_guard_workers::workers::TaskNeeds::Stack {
                stacking_version: psf_stacking::hosted::SEIZA_STACKING_OUTPUT_VERSION.into(),
                release: env!("CARGO_PKG_VERSION").into(),
            },
            spec: serde_json::json!({}),
            inputs: Vec::new(),
            outputs: Vec::new(),
        })
        .unwrap();
    let client = Client::new(&server.address, &server.secret).unwrap();
    let (offers, _) = LocalTools {
        slots: 1,
        stack_channel: Some(psf_guard_stack_preview::remote_channel::execute),
        ..Default::default()
    }
    .offers(1, &WorkChoice::parse(&["stack".into()]).unwrap());
    let session = client
        .register(&Registration {
            protocol: PROTOCOL_VERSION,
            name: "test-worker".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            offers,
            files: FileAccess::default(),
        })
        .await
        .unwrap()
        .session;
    let assignment = client
        .claim(&session, Duration::from_secs(1))
        .await
        .unwrap()
        .expect("the task");

    let mut png = Vec::new();
    image::RgbImage::new(4, 3)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let mut huge = png.clone();
    huge[16..20].copy_from_slice(&5000u32.to_be_bytes());
    let mut lost = assignment.clone();
    lost.lease = "an earlier lease".into();
    for (assignment, image, refused) in [
        (&assignment, b"not a PNG".to_vec(), Some("not a PNG")),
        (&assignment, huge, Some("larger than 4096")),
        (&lost, png.clone(), Some("")),
        (&assignment, png.clone(), None),
    ] {
        let sent = client.preview(&session, assignment, image, 2).await;
        match refused {
            Some(why) => assert!(
                sent.as_ref()
                    .is_err_and(|error| error.to_string().contains(why)),
                "{:?}",
                sent.map_err(|error| error.to_string())
            ),
            None => sent.unwrap(),
        }
    }
    client
        .complete(
            &session,
            &assignment,
            &Completion {
                result: serde_json::json!({}),
                outputs: Vec::new(),
            },
        )
        .await
        .unwrap();
    let mut received = Vec::new();
    tokio::task::block_in_place(|| {
        ticket.wait_with(psf_guard_workers::workers::Waiting {
            stopped: &|| false,
            progress: &mut |_, _| {},
            events: &mut |_| {},
            preview: &mut |image| received.push((image.png.to_vec(), image.frames)),
            finish_on_stop: None,
        })
    })
    .unwrap();
    assert_eq!(received, [(png, 2)]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worker_stacks_a_mosaic_to_the_same_pixels_as_this_server() {
    use psf_guard_stack_preview::remote_channel::testing;
    let frames = tempfile::tempdir().unwrap();
    let mosaic = testing::synthetic_mosaic(frames.path());
    let here = tempfile::tempdir().unwrap();
    let local = {
        let (mosaic, directory) = (mosaic.clone(), here.path().to_path_buf());
        tokio::task::spawn_blocking(move || testing::stack_here(&mosaic, &directory))
            .await
            .unwrap()
    };
    assert_eq!(
        local
            .dispositions
            .iter()
            .filter(|d| *d == "accepted")
            .count(),
        8,
        "{:?} {:?}",
        local.dispositions,
        local.notes
    );

    for files in [
        FileAccess::default(),
        FileAccess {
            mode: FileMode::Shared,
            maps: Vec::new(),
        },
    ] {
        let shared = files.mode == FileMode::Shared;
        let server = server().await;
        server.state.jobs.workers.board.set_placement(
            psf_guard_workers::remote_work::protocol::TaskKind::StackChannel,
            psf_guard_core::db_registry::WorkPlacement::WorkersOnly,
        );
        let work = tempfile::tempdir().unwrap();
        let (stop, worker) = start_worker_taking(
            &server,
            files,
            work.path(),
            WorkChoice::parse(&["stack".into()]).unwrap(),
        );
        eventually("the worker connects", || {
            connected(&server).is_some_and(|worker| !shared || worker.exchange_shared)
        })
        .await;
        let there = tempfile::tempdir().unwrap();
        // A capture-order checkpoint of this target and filter, which a
        // mosaic does not replace.
        for name in ["resume.ctx", "resume.json"] {
            std::fs::write(there.path().join(name), name).unwrap();
        }
        let remote = {
            let (state, mosaic, directory) = (
                Arc::clone(&server.state),
                mosaic.clone(),
                there.path().to_path_buf(),
            );
            tokio::task::spawn_blocking(move || {
                testing::stack_on_worker(&state, &mosaic, &directory)
            })
            .await
            .unwrap()
        };
        assert_eq!(remote.dispositions, local.dispositions);
        assert_eq!(remote.pixels, local.pixels, "the same mosaic, bit for bit");
        assert!(local.maps.is_some(), "a mosaic keeps its maps");
        assert_eq!(remote.maps, local.maps);
        for name in ["resume.ctx", "resume.json"] {
            assert_eq!(
                std::fs::read_to_string(there.path().join(name)).unwrap(),
                name,
                "a mosaic leaves this server's checkpoint alone"
            );
        }
        drop(stop);
        worker.await.unwrap().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_worker_takes_no_new_task_until_it_resumes_and_lists_the_one_it_runs() {
    use psf_guard_stack_preview::remote_channel::testing;
    let frames = tempfile::tempdir().unwrap();
    let group = testing::synthetic_group(frames.path());
    let server = server().await;
    server.state.jobs.workers.board.set_placement(
        psf_guard_workers::remote_work::protocol::TaskKind::StackChannel,
        psf_guard_core::db_registry::WorkPlacement::WorkersOnly,
    );
    let control = WorkerControl::default();
    control.set_paused(true);
    let work = tempfile::tempdir().unwrap();
    let (stop, worker) = start_controlled_worker(
        &server,
        FileAccess::default(),
        work.path(),
        WorkChoice::parse(&["stack".into()]).unwrap(),
        control.clone(),
    );
    eventually("the worker connects", || connected(&server).is_some()).await;
    assert_eq!(control.status().connection, control::Connection::Connected);
    let there = tempfile::tempdir().unwrap();
    let stacked = {
        let (state, group, directory) = (
            Arc::clone(&server.state),
            group.clone(),
            there.path().to_path_buf(),
        );
        tokio::task::spawn_blocking(move || testing::stack_on_worker(&state, &group, &directory))
    };
    eventually("the channel is queued", || {
        !server.state.jobs.workers.board.summary().1.is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        server.state.jobs.workers.board.summary().1.len(),
        1,
        "a paused worker leaves the channel in the queue"
    );
    control.set_paused(false);
    eventually("the worker lists the channel it stacks", || {
        !control.status().tasks.is_empty()
    })
    .await;
    assert!(control.status().tasks[0]
        .label
        .starts_with("Stack of 5 frames"));
    let stacked = stacked.await.unwrap();
    assert_eq!(stacked.dispositions.len(), 5);
    eventually("the finished channel leaves the list", || {
        control.status().tasks.is_empty()
    })
    .await;
    drop(stop);
    worker.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_controls_answer_only_with_the_secret_and_go_away_when_the_worker_quits() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("worker-control.json");
    let control = WorkerControl::default();
    let quitting = control.clone();
    let served = tokio::spawn(control::serve_control(
        control.clone(),
        file.clone(),
        async move { quitting.quitting().await },
    ));
    eventually("the control file is written", || file.exists()).await;
    let client = control::ControlClient::find(&file).unwrap();
    assert!(!client.status().await.unwrap().paused);
    client.pause().await.unwrap();
    assert!(control.status().paused);
    client.resume().await.unwrap();
    assert!(!control.status().paused);

    let written = control::ControlFile::read(&file).unwrap();
    let refused = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/pause", written.port))
        .header(control::SECRET_HEADER, "a guess")
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert!(!control.status().paused);

    client.quit().await.unwrap();
    served.await.unwrap().unwrap();
    assert!(!file.exists(), "the control file goes with the worker");
}

/// GraXpert on a remote worker: the worker offers it, the server sends a
/// stack, the worker runs GraXpert (a stand-in here) and sends the stack
/// back with its background taken out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_worker_runs_graxpert_on_a_stack_the_server_sends() {
    use psf_studio_core::tools::graxpert::testing::{arguments, rising_model, stand_in};
    let tool_folder = tempfile::tempdir().unwrap();
    let (width, height) = (32, 16);
    let program = stand_in(
        tool_folder.path(),
        &rising_model(width, height, 1, 0.1, 0.2),
    );
    let server = server().await;
    let work = tempfile::tempdir().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let worker = tokio::spawn(serve(
        WorkerOptions {
            server: server.address.clone(),
            token: server.secret.clone(),
            name: "test-worker".into(),
            files: FileAccess::default(),
            work_dir: work.path().to_path_buf(),
            tools: LocalTools {
                graxpert: Some(program),
                slots: 1,
                ..Default::default()
            },
            work: WorkChoice::default(),
            slots: 1,
            control: WorkerControl::default(),
        },
        async {
            let _ = stopped.await;
        },
    ));
    eventually("the worker connects", || connected(&server).is_some()).await;
    // The worker's registration lists GraXpert with its version and model.
    let board = Arc::clone(&server.state.jobs.workers.board);
    let schema = board
        .step_offers()
        .into_iter()
        .flat_map(|(_, _, offers)| offers)
        .find(|offer| offer.provider == "graxpert")
        .expect("the worker offers GraXpert")
        .schema;
    assert_eq!(schema.cli_version, "9.9.9 bge-ai 1.0.1");

    // A sky with the gradient the stand-in's model has, from 0 to 50 000
    // ADU.
    let mut data: Vec<f32> = (0..width * height)
        .map(|at| 50_000.0 * (0.1 + 0.2 * (at % width) as f32 / (width - 1) as f32))
        .collect();
    data[0] = 0.0;
    data[width * height - 1] = 50_000.0;
    let image = seiza_stacking::LinearImage::new(width, height, 1, data).unwrap();
    let request = seiza_stacking::ExternalToolRequest {
        tool: "graxpert".into(),
        parameters: vec![(
            "smoothing".to_string(),
            seiza_stacking::ExternalParameterValue::Float(0.25),
        )],
        device: None,
    };
    let (ran, heard) = tokio::task::spawn_blocking(move || {
        let mut heard = Vec::new();
        let ran = psf_guard_workers::workers::rc_astro::run_on_board(
            &board,
            true,
            psf_guard_workers::workers::rc_astro::ToolStep {
                schema: &schema,
                request: &request,
                image: &image,
                headers: &[],
            },
            None,
            &mut |_, worker| heard.push(worker.map(str::to_string)),
        );
        (ran, heard)
    })
    .await
    .unwrap();
    let processed = ran.unwrap().image;
    assert!(heard.contains(&Some("test-worker".into())), "{heard:?}");
    assert!(arguments(tool_folder.path()).contains("-smoothing 0.25 "));
    // The sky is level at the model's mean, on the stack's own scale.
    let sky = |x: usize| processed.data[5 * width + x];
    assert!((sky(2) - sky(29)).abs() < 1.0, "{} {}", sky(2), sky(29));
    assert!((sky(10) - 50_000.0 * 0.2).abs() < 1.0, "{}", sky(10));
    // One download and one upload.
    assert_eq!(server.transfers.load(Ordering::SeqCst), 2);

    drop(stop);
    worker.await.unwrap().unwrap();
}
