//! Tests of `psf_guard_director::collaboration_auth::transfers::worker` that need the server.
use super::*;
use crate::tests::director_tests::collaboration_auth::{add, fixture, mock};
use axum::{
    body::{to_bytes, Body},
    http::Request as HttpRequest,
    routing::put,
};
use psf_guard_director::collaboration_auth::transfers::worker::*;
use psf_guard_director::collaboration_auth::transfers::Request;
use psf_guard_director::collaboration_auth::transfers::*;
use psf_guard_director::collaboration_auth::*;
use psf_guard_director_meta::collaboration_connection::ConnectionBinding;
use psf_guard_director_meta::transfer::{Job, State as TransferState};
use serde_json::{json, Value};
use std::time::Duration;

/// After a plan leaves its collaboration and rejoins, the automatic pass
/// queues the same cohort again; while the import is gone it skips it.
#[tokio::test]
async fn an_automatic_cohort_queues_again_after_a_rejoin() {
    use psf_guard_director_interop::{astrocollab::Source, collaboration::prepare_import};
    let (_dir, state, app, rig) = fixture().await;
    let connection = add(&app, rig, "http://127.0.0.1:9/", &[]).await;
    let service = state.director().cloned().unwrap();
    let p = prepare_import(
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../crates/director/interop/tests/fixtures/starfront-tonight.json"
        )),
        &Source::new("https://collab.example", "000000000001", false).unwrap(),
        "2026-10-05",
        "000000000004",
    )
    .unwrap();
    let import = |p: psf_guard_director_interop::collaboration::PreparedImport| {
        let service = service.clone();
        async move {
            service
                .run(move |s| {
                    let preview = s.preview_collaboration_import(&p, rig)?;
                    s.apply_collaboration_import(&p, rig, &preview.review_digest, 1000)
                        .map(|_| ())
                })
                .await
                .unwrap()
        }
    };
    import(p.clone()).await;
    let image = Uuid::new_v4();
    let request = || -> Request {
        serde_json::from_value(json!({
            "selection": {"import_id": p.import_id(), "catalog": "rig", "panel": 0, "image_guids": [image]},
            "automatic": true
        }))
        .unwrap()
    };
    let claimed = |service: Arc<Service>| {
        let import = p.import_id();
        async move {
            service
                .query(move |s| s.raw_transfer_sources(connection, import, 0))
                .await
                .unwrap()
        }
    };
    assert!(queue_automatic(service.clone(), connection, request())
        .await
        .unwrap());
    assert!(!queue_automatic(service.clone(), connection, request())
        .await
        .unwrap());
    assert!(claimed(service.clone()).await.contains_key(&image));

    let plan = p.project_id();
    service
        .clone()
        .run(move |s| s.leave_collaboration(plan).map(|_| ()))
        .await
        .unwrap();
    // The import is gone: the pass skips the cohort without failing.
    assert!(!queue_automatic(service.clone(), connection, request())
        .await
        .unwrap());
    // The cancelled transfer no longer reserves its frames.
    assert!(claimed(service.clone()).await.is_empty());

    import(p.clone()).await;
    assert!(queue_automatic(service.clone(), connection, request())
        .await
        .unwrap());
    let jobs = service.clone().query(|s| s.transfers()).await.unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].state, TransferState::Preparing);
    assert!(!queue_automatic(service.clone(), connection, request())
        .await
        .unwrap());
}

async fn upload_fixture(
    reply: Router,
) -> (
    tempfile::TempDir,
    Arc<AppState>,
    Arc<Service>,
    Job,
    ConnectionBinding,
    Package,
    Artifact,
    tokio::task::JoinHandle<()>,
) {
    let (url, server) = mock(reply).await;
    let (dir, state, app, rig) = fixture().await;
    let connection = add(&app, rig, &url, &[]).await;
    let service = state.director().cloned().unwrap();
    let b = binding(service.clone(), connection).await.unwrap();
    let mut job = service
        .clone()
        .run(move |s| s.create_transfer(connection, json!({}), 100))
        .await
        .unwrap();
    job.state = TransferState::Uploading;
    let job = save(service.clone(), job).await.unwrap();
    let path = dir.path().join("raw.fits");
    seiza_fits::write_f32_image(&path, 2, 2, seiza_fits::F32ImageData::Mono(&[1.0; 4]), &[])
        .unwrap();
    let (hash, bytes, modified) = prepare::hash_file(&path).unwrap();
    let artifact = Artifact {
        name: "test.fits".into(),
        kind: "light".into(),
        path,
        hash,
        bytes,
        modified,
    };
    let package = Package {
        staging_root: dir.path().join("staging"),
        owner: Some("owner".into()),
        catalog_id: Uuid::new_v4(),
        rig_id: rig,
        base_url: url,
        agent_id: "test-agent".into(),
        project: "test-project".into(),
        label: "Test".into(),
        catalog: "test".into(),
        manifest: Value::Null,
        guard: String::new(),
        artifacts: vec![artifact.clone()],
        warnings: vec![],
    };
    (dir, state, service, job, b, package, artifact, server)
}

#[tokio::test]
async fn shared_delivery_ledger_skips_repeated_jobs_but_uploads_changed_bytes() {
    let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = sent.clone();
    let remote = Router::new().route(
        "/api/v1/projects/{project}/files/{name}",
        put(move |request: HttpRequest<Body>| {
            let seen = seen.clone();
            async move {
                let name = request.uri().path().rsplit('/').next().unwrap().to_owned();
                let bytes = to_bytes(request.into_body(), 1_048_576).await.unwrap();
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Json(
                    json!({"file":{"name":name,"kind":"light","bytes":bytes.len(),"user":"owner"}}),
                )
            }
        }),
    );
    let (_dir, state, service, mut job, b, mut package, mut artifact, server) =
        upload_fixture(remote).await;
    for n in 0..3 {
        if n > 0 {
            let connection = b.id;
            job = service
                .clone()
                .run(move |s| s.create_transfer(connection, json!({"batch":n}), 100))
                .await
                .unwrap();
            job.state = TransferState::Uploading;
        }
        if n == 2 {
            seiza_fits::write_f32_image(
                &artifact.path,
                2,
                2,
                seiza_fits::F32ImageData::Mono(&[2.0; 4]),
                &[],
            )
            .unwrap();
            (artifact.hash, artifact.bytes, artifact.modified) =
                prepare::hash_file(&artifact.path).unwrap();
        }
        artifact.name = format!("psfg-light-{}.fits", artifact.hash);
        package.artifacts = vec![artifact.clone()];
        job.package = Some(serde_json::to_value(&package).unwrap());
        job = save(service.clone(), job).await.unwrap();
        assert!(deliver_files(
            &state,
            service.clone(),
            &mut job,
            &b,
            &package,
            "test-token",
            &Default::default()
        )
        .await
        .unwrap());
        assert_eq!(job.completed.len(), 1);
        assert_eq!(
            sent.load(std::sync::atomic::Ordering::SeqCst),
            if n == 2 { 2 } else { 1 }
        );
        job.state = TransferState::Complete;
        job = save(service.clone(), job).await.unwrap();
    }
    server.abort();
    server.await.ok();
}

#[tokio::test]
async fn transfer_streams_exact_original_bytes_and_accepts_duplicate_receipt() {
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = count.clone();
    let received = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let snapshots = received.clone();
    let remote=Router::new().route("/api/v1/projects/{project}/files/{name}",put(move|request:HttpRequest<Body>|{
        let seen=seen.clone();let snapshots=snapshots.clone();async move {
            assert_eq!(request.headers()["authorization"],"Bearer test-token");
            let length=request.headers()["content-length"].to_str().unwrap().parse::<usize>().unwrap();
            let bytes=to_bytes(request.into_body(),1_048_576).await.unwrap();
            assert_eq!(bytes.len(),length);assert!(bytes.starts_with(b"SIMPLE"));
            snapshots.lock().unwrap().push(bytes.to_vec());
            let already=seen.fetch_add(1,std::sync::atomic::Ordering::SeqCst)>0;
            Json(json!({"file":{"name":"test.fits","kind":"light","bytes":length,"user":"owner"},"already":already}))
        }
    }));
    let (_dir, state, service, job, b, package, artifact, server) = upload_fixture(remote).await;
    let before = std::fs::read(&artifact.path).unwrap();
    assert!(upload(
        &state,
        service.clone(),
        &job,
        &b,
        &package,
        &artifact,
        "test-token"
    )
    .await
    .unwrap());
    assert!(
        upload(&state, service, &job, &b, &package, &artifact, "test-token")
            .await
            .unwrap()
    );
    assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(
        *received.lock().unwrap(),
        vec![before.clone(), before.clone()]
    );
    assert_eq!(std::fs::read(&artifact.path).unwrap(), before);
    server.abort();
    server.await.ok();
}

#[tokio::test]
#[ignore = "Requires STARFRONT_REFERENCE and STARFRONT_PYTHON for an isolated upstream upload server"]
async fn upstream_starfront_upload_receipts_and_duplicate_delivery() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    struct Reference(std::process::Child);
    impl Drop for Reference {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let (dir, state, service, job, mut b, mut package, mut artifact, mock_server) =
        upload_fixture(Router::new()).await;
    mock_server.abort();
    mock_server.await.ok();
    let root = dir.path().join("upstream");
    let mut process = Reference(
        Command::new(std::env::var("STARFRONT_PYTHON").expect("Set Starfront Python path"))
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../tests/support/starfront_upload_server.py"
            ))
            .arg(std::env::var("STARFRONT_REFERENCE").expect("Set Starfront checkout path"))
            .arg(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(process.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let remote: Value =
        serde_json::from_str(&line).expect("Starfront upload fixture did not start");
    let token = std::fs::read_to_string(remote["token_file"].as_str().unwrap()).unwrap();
    b.base_url = remote["url"].as_str().unwrap().into();
    b.agent_id = Some(remote["agent"].as_str().unwrap().into());
    let client = Remote::new(&b).unwrap();
    let projects: Value = serde_json::from_slice(
        &client
            .get("files/projects", Some(&token), None)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(projects["signedIn"], true);
    let project = remote["project"].as_str().unwrap();
    let listing = format!("projects/{project}/files");
    let before: Value =
        serde_json::from_slice(&client.get(&listing, Some(&token), None).await.unwrap()).unwrap();
    assert_eq!(before["me"], remote["owner"]);
    assert!(before["files"].as_array().unwrap().is_empty());
    package.project = project.into();
    package.owner = before["me"].as_str().map(str::to_owned);
    artifact.name = format!("psfg-light-{}.fits", artifact.hash);
    for _ in 0..2 {
        assert!(upload(
            &state,
            service.clone(),
            &job,
            &b,
            &package,
            &artifact,
            &token
        )
        .await
        .unwrap());
    }
    let after: Value =
        serde_json::from_slice(&client.get(&listing, Some(&token), None).await.unwrap()).unwrap();
    let files = after["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["name"], artifact.name);
    assert_eq!(files[0]["bytes"], artifact.bytes);
    let received = root
        .join("files")
        .join(project)
        .join(remote["owner"].as_str().unwrap())
        .join("lights")
        .join(&artifact.name);
    assert_eq!(
        std::fs::read(received).unwrap(),
        std::fs::read(&artifact.path).unwrap()
    );
}

#[tokio::test]
async fn wrong_acknowledgment_is_not_marked_delivered() {
    let remote = Router::new().route(
        "/api/v1/projects/{project}/files/{name}",
        put(|| async { Json(json!({"file":{"name":"wrong.fits","kind":"light","bytes":1}})) }),
    );
    let (_dir, state, service, job, b, package, artifact, server) = upload_fixture(remote).await;
    assert!(upload(
        &state,
        service.clone(),
        &job,
        &b,
        &package,
        &artifact,
        "test-token"
    )
    .await
    .is_err());
    assert!(service
        .query(move |s| s.transfer(job.id))
        .await
        .unwrap()
        .unwrap()
        .completed
        .is_empty());
    server.abort();
    server.await.ok();
}

#[tokio::test]
async fn paused_work_and_changed_sources_never_start_an_upload() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let remote = Router::new().route(
        "/api/v1/projects/{project}/files/{name}",
        put(move || {
            let seen = seen.clone();
            async move {
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Json(json!({}))
            }
        }),
    );
    let (_dir, state, service, job, b, package, artifact, server) = upload_fixture(remote).await;
    let id = job.id;
    let revision = job.revision;
    service
        .clone()
        .run(move |s| s.control_transfer(id, revision, "pause"))
        .await
        .unwrap();
    assert!(!upload(
        &state,
        service.clone(),
        &job,
        &b,
        &package,
        &artifact,
        "test-token"
    )
    .await
    .unwrap());
    std::fs::write(&artifact.path, b"Changed after review").unwrap();
    assert!(
        upload(&state, service, &job, &b, &package, &artifact, "test-token")
            .await
            .is_err()
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(std::fs::read_dir(&package.staging_root).unwrap().count(), 0);
    server.abort();
    server.await.ok();
}

#[tokio::test]
async fn shutdown_interrupts_a_stalled_upload_without_waiting_for_its_timeout() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let ready = entered.clone();
    let remote = Router::new().route(
        "/api/v1/projects/{project}/files/{name}",
        put(move || {
            let ready = ready.clone();
            async move {
                ready.notify_one();
                tokio::time::sleep(Duration::from_secs(120)).await;
                Json(json!({}))
            }
        }),
    );
    let (_dir, state, service, job, b, package, artifact, server) = upload_fixture(remote).await;
    let stop = state.shutdown.clone();
    let task = tokio::spawn(async move {
        entered.notified().await;
        stop.begin();
    });
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        upload(
            &state,
            service.clone(),
            &job,
            &b,
            &package,
            &artifact,
            "test-token",
        ),
    )
    .await
    .unwrap();
    assert!(result.is_err());
    assert!(service
        .query(move |s| s.transfer(job.id))
        .await
        .unwrap()
        .unwrap()
        .completed
        .is_empty());
    task.await.unwrap();
    server.abort();
    server.await.ok();
}
