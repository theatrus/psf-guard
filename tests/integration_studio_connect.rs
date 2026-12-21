//! Connecting PSF Studio: a code approved by a signed-in person, or a link
//! ticket, traded for a Studio token, and what that token may do.

use axum::{
    body::Body,
    http::{header::COOKIE, Method, Request, StatusCode},
    middleware,
    routing::get,
    Router,
};
use http_body_util::BodyExt;
use psf_guard_auth::ServerAuth;
use psf_guard_core::{
    auth_registry::{AccessRole, AuthRegistry, AuthUserRecord},
    config::ServerAuthConfig,
};
use psf_guard_server::state::AppState;
use psf_stacking::ids::DatabaseId;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

fn app(directory: &tempfile::TempDir) -> Router {
    app_and_state(directory).0
}

fn app_and_state(directory: &tempfile::TempDir) -> (Router, Arc<AppState>) {
    let database_registry_path = directory.path().join("config.json");
    let auth_registry_path = AuthRegistry::path_for_database_registry(&database_registry_path);
    let mut registry = AuthRegistry::default();
    for (name, role) in [
        ("viewer", AccessRole::ReadOnly),
        ("editor", AccessRole::ReadWrite),
    ] {
        registry
            .add(
                AuthUserRecord::new(name, role, &format!("{name}-secret")).unwrap(),
                false,
            )
            .unwrap();
    }
    registry.save(&auth_registry_path).unwrap();
    let config = ServerAuthConfig {
        session_hours: Some(1),
        secure_cookie: Some(false),
        allow_read_only_compute: false,
    };
    let state = Arc::new(AppState::new_for_test(
        Connection::open_in_memory().unwrap(),
    ));
    state.access.set_server_auth(Some(
        ServerAuth::from_sources(Some(&config), &registry, 3000)
            .unwrap()
            .unwrap(),
    ));
    state.registry.set_path(Some(database_registry_path));
    let real = psf_guard_server::api_router(Arc::clone(&state));
    // A stand-in catalog route that is only a read and a write.
    let stand_ins = Router::new()
        .route(
            "/catalog",
            get(|| async { "catalog" }).put(|| async { "changed" }),
        )
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            psf_guard_server::authorize_api,
        ))
        .with_state(Arc::clone(&state));
    (Router::new().nest("/api", real.merge(stand_ins)), state)
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    body: Value,
    cookie: Option<&str>,
    token: Option<&str>,
) -> (StatusCode, Value, Option<String>) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        Body::from(body.to_string())
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let cookie = response.headers().get("set-cookie").map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    });
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, value, cookie)
}

fn document() -> Value {
    serde_json::from_str(&psf_studio_core::studio::Document::new("Nebula").to_json()).unwrap()
}

fn new_document() -> Value {
    json!({ "name": "Nebula", "project_id": 11, "target_id": 17, "document": document() })
}

async fn login(app: &Router, username: &str) -> String {
    let (status, _, cookie) = send(
        app,
        Method::POST,
        "/api/auth/login",
        json!({"username": username, "password": format!("{username}-secret")}),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    cookie.unwrap()
}

/// Connect, allow as `username`, and collect the token.
async fn connected(app: &Router, username: &str) -> (String, Value) {
    let (status, started, _) = send(
        app,
        Method::POST,
        "/api/auth/studio/connect",
        json!({"client_name": "Observatory Mac"}),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let started = &started["data"];
    let connect_id = started["connect_id"].as_str().unwrap().to_string();
    let code = started["user_code"].as_str().unwrap().to_string();
    assert_eq!(
        started["approve_path"],
        format!("/#/studio-connect?code={code}")
    );
    let trade = json!({"connect_id": connect_id});
    let (_, waiting, _) = send(
        app,
        Method::POST,
        "/api/auth/studio/token",
        trade.clone(),
        None,
        None,
    )
    .await;
    assert_eq!(waiting["data"]["status"], "waiting");

    let cookie = login(app, username).await;
    let (status, shown, _) = send(
        app,
        Method::GET,
        &format!("/api/auth/studio/approve?code={}", code.to_lowercase()),
        Value::Null,
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    assert_eq!(shown["data"]["client_name"], "Observatory Mac");
    let (status, _, _) = send(
        app,
        Method::POST,
        "/api/auth/studio/approve",
        json!({"code": code, "allow": true}),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, approved, _) = send(
        app,
        Method::POST,
        "/api/auth/studio/token",
        trade.clone(),
        None,
        None,
    )
    .await;
    let approved = approved["data"].clone();
    assert_eq!(approved["status"], "approved", "{approved}");
    // Answered once.
    let (_, again, _) = send(
        app,
        Method::POST,
        "/api/auth/studio/token",
        trade,
        None,
        None,
    )
    .await;
    assert_eq!(again["data"]["status"], "expired");
    (approved["token"].as_str().unwrap().to_string(), approved)
}

#[tokio::test]
async fn an_editor_connects_studio_which_reads_and_saves_documents_only() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    let (token, approved) = connected(&app, "editor").await;
    assert_eq!(approved["username"], "editor");
    assert_eq!(approved["role"], "read_write");
    assert_eq!(approved["saves_documents"], true);
    assert!(approved["expires_at"].is_i64());

    let call = |method, uri: &'static str| {
        let app = app.clone();
        let token = token.clone();
        async move {
            send(&app, method, uri, json!({}), None, Some(&token))
                .await
                .0
        }
    };
    assert_eq!(call(Method::GET, "/api/catalog").await, StatusCode::OK);
    assert_eq!(
        call(Method::GET, "/api/db/test/studio-documents").await,
        StatusCode::OK
    );
    let (status, created, _) = send(
        &app,
        Method::POST,
        "/api/db/test/studio-documents",
        new_document(),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    // Nothing else is written with it, although its user is an editor.
    assert_eq!(
        call(Method::PUT, "/api/catalog").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(call(Method::POST, "/api/mcp").await, StatusCode::FORBIDDEN);
    assert_eq!(
        call(Method::GET, "/api/auth/tokens").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(Method::POST, "/api/auth/studio/ticket").await,
        StatusCode::FORBIDDEN
    );

    // The token list shows it as a Studio connection.
    let cookie = login(&app, "editor").await;
    let (_, tokens, _) = send(
        &app,
        Method::GET,
        "/api/auth/tokens",
        Value::Null,
        Some(&cookie),
        None,
    )
    .await;
    let studio = tokens["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|token| token["scope"] == "studio")
        .expect("a Studio token");
    assert_eq!(studio["label"], "PSF Studio on Observatory Mac");

    // Signing out revokes the token it presents.
    let (status, _, _) = send(
        &app,
        Method::POST,
        "/api/auth/studio/disconnect",
        Value::Null,
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        call(Method::GET, "/api/catalog").await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn studio_lists_the_server_s_catalog_files_only_when_signed_in() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    let list = "/api/astrometry/catalogs/files";
    let one = "/api/astrometry/catalogs/files/gaia_photometry";

    // With no sign-in, neither the list nor a file is given.
    for uri in [list, one] {
        let (status, _, _) = send(&app, Method::GET, uri, Value::Null, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (status, _, _) = send(
        &app,
        Method::GET,
        list,
        Value::Null,
        None,
        Some("not-a-token"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A Studio token of a read-only account reads the list.
    let (token, _) = connected(&app, "viewer").await;
    let (status, listed, _) = send(&app, Method::GET, list, Value::Null, None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let files = listed["data"]["files"].as_array().expect("a list of files");
    for file in files {
        assert!(file["key"].is_string() && file["bytes"].is_u64(), "{file}");
        assert!(
            matches!(
                file["kind"].as_str(),
                Some("catalog" | "noise_model" | "sharpen_model")
            ),
            "{file}"
        );
    }

    // A file is given by a key in the list and by nothing else: a path is
    // not a key, however it is spelled.
    for key in [
        "nothing",
        "noise_model/..%2F..%2Fonnxruntime.current",
        "..%2F..%2F..%2Fetc%2Fpasswd",
        "%2Fetc%2Fpasswd",
    ] {
        let (status, _, _) = send(
            &app,
            Method::GET,
            &format!("{list}/{key}"),
            Value::Null,
            None,
            Some(&token),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{key}");
    }
}

#[tokio::test]
async fn a_viewer_connects_studio_which_cannot_save_documents() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    let (token, approved) = connected(&app, "viewer").await;
    assert_eq!(approved["saves_documents"], false);
    let (status, _, _) = send(
        &app,
        Method::POST,
        "/api/db/test/studio-documents",
        new_document(),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = send(
        &app,
        Method::GET,
        "/api/db/test/studio-documents",
        Value::Null,
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_denied_code_gives_no_token_and_a_wrong_code_is_not_found() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    let (_, started, _) = send(
        &app,
        Method::POST,
        "/api/auth/studio/connect",
        json!({}),
        None,
        None,
    )
    .await;
    let connect_id = started["data"]["connect_id"].as_str().unwrap().to_string();
    let code = started["data"]["user_code"].as_str().unwrap().to_string();
    let cookie = login(&app, "editor").await;
    let (status, _, _) = send(
        &app,
        Method::POST,
        "/api/auth/studio/approve",
        json!({"code": "AAAA-AAAA", "allow": true}),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Approval needs a signed-in person.
    let (status, _, _) = send(
        &app,
        Method::POST,
        "/api/auth/studio/approve",
        json!({"code": code, "allow": true}),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    send(
        &app,
        Method::POST,
        "/api/auth/studio/approve",
        json!({"code": code, "allow": false}),
        Some(&cookie),
        None,
    )
    .await;
    let (_, denied, _) = send(
        &app,
        Method::POST,
        "/api/auth/studio/token",
        json!({"connect_id": connect_id}),
        None,
        None,
    )
    .await;
    assert_eq!(denied["data"]["status"], "denied");
    assert!(denied["data"].get("token").is_none());
}

#[tokio::test]
async fn a_link_ticket_trades_once_for_a_token() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    let cookie = login(&app, "editor").await;
    let (status, issued, _) = send(
        &app,
        Method::POST,
        "/api/auth/studio/ticket",
        Value::Null,
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ticket = issued["data"]["ticket"].as_str().unwrap().to_string();
    let trade = json!({"ticket": ticket, "client_name": "Laptop"});
    let (_, approved, _) = send(
        &app,
        Method::POST,
        "/api/auth/studio/token",
        trade.clone(),
        None,
        None,
    )
    .await;
    assert_eq!(approved["data"]["status"], "approved");
    assert_eq!(approved["data"]["username"], "editor");
    let (_, again, _) = send(
        &app,
        Method::POST,
        "/api/auth/studio/token",
        trade,
        None,
        None,
    )
    .await;
    assert_eq!(again["data"]["status"], "expired");
}

/// Sends raw bytes, as Studio uploads a file.
async fn upload(app: &Router, uri: &str, bytes: &[u8], token: &str) -> StatusCode {
    let request = Request::builder()
        .method(Method::PUT)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(bytes.to_vec()))
        .unwrap();
    app.clone().oneshot(request).await.unwrap().status()
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[tokio::test]
async fn studio_saves_revisions_files_and_exports_and_a_stale_save_conflicts() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    let (token, _) = connected(&app, "editor").await;
    let base = "/api/db/test/studio-documents";
    let call = |method: Method, uri: String, body: Value| {
        let app = app.clone();
        let token = token.clone();
        async move {
            let (status, value, _) = send(&app, method, &uri, body, None, Some(&token)).await;
            (status, value)
        }
    };

    // The edited file goes up first; a wrong hash is refused.
    let edited = b"pixels an editor saved";
    let sha = sha256(edited);
    assert_eq!(
        upload(
            &app,
            &format!("{base}/files/{}", "0".repeat(64)),
            edited,
            &token
        )
        .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        upload(&app, &format!("{base}/files/{sha}"), edited, &token).await,
        StatusCode::OK
    );
    let mut new = new_document();
    new["files"] = json!([{ "role": "edited", "sha256": sha, "name": "Nebula.edit.tif" }]);
    let (status, created) = call(Method::POST, base.to_string(), new).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["data"]["id"].as_str().unwrap().to_string();

    // Two computers start from revision 1; the second save conflicts.
    let save = json!({ "base_revision": 1, "document": document() });
    let (status, saved) = call(Method::PUT, format!("{base}/{id}"), save.clone()).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["data"]["revisions"][1]["revision"], 2);
    assert_eq!(saved["data"]["revisions"][1]["saved_by"], "editor");
    // The first save sent again, as after a lost reply, is saved once.
    let (status, again) = call(Method::PUT, format!("{base}/{id}"), save).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["data"]["revisions"].as_array().unwrap().len(), 2);
    let other: Value =
        serde_json::from_str(&psf_studio_core::studio::Document::new("Other").to_json()).unwrap();
    let stale = json!({ "base_revision": 1, "document": other });
    let (status, conflict) = call(Method::PUT, format!("{base}/{id}"), stale).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["data"]["revisions"][1]["revision"], 2);

    // A revision reads back as the document; the file downloads.
    let (status, revision) =
        call(Method::GET, format!("{base}/{id}/revisions/2"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revision["name"], "Nebula");
    let request = Request::builder()
        .uri(format!("{base}/files/{sha}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], edited);

    // An export of revision 2.
    let picture = b"an exported picture";
    let export_sha = sha256(picture);
    upload(&app, &format!("{base}/files/{export_sha}"), picture, &token).await;
    let (status, exported) = call(
        Method::POST,
        format!("{base}/{id}/exports"),
        json!({ "sha256": export_sha, "revision": 2, "name": "Nebula.tif", "format": "tif" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{exported}");
    assert_eq!(exported["data"]["exports"][0]["size"], picture.len());

    let (_, listed) = call(Method::GET, format!("{base}?project=11"), Value::Null).await;
    assert_eq!(listed["data"][0]["revision"], 2);
    assert_eq!(listed["data"][0]["exports"][0]["name"], "Nebula.tif");

    // Delete removes it, and the files only it used.
    let (status, _) = call(Method::DELETE, format!("{base}/{id}"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(Method::GET, format!("{base}/{id}"), Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(Method::GET, format!("{base}/files/{sha}"), Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_create_sent_again_with_its_id_makes_one_document() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    let (token, _) = connected(&app, "editor").await;
    let base = "/api/db/test/studio-documents";
    let id = "0b1c8f9e-7d6a-4c3b-9a8e-1f2d3c4b5a69";
    let mut new = new_document();
    new["id"] = json!(id);
    let (status, created, _) =
        send(&app, Method::POST, base, new.clone(), None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["data"]["id"], id);
    let (status, again, _) = send(&app, Method::POST, base, new.clone(), None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["data"], created["data"]);
    let (_, listed, _) = send(
        &app,
        Method::GET,
        &format!("{base}?project=11"),
        Value::Null,
        None,
        Some(&token),
    )
    .await;
    assert_eq!(listed["data"].as_array().unwrap().len(), 1);

    // Once another computer saved, the same create is a conflict.
    let changed: Value =
        serde_json::from_str(&psf_studio_core::studio::Document::new("Changed").to_json()).unwrap();
    let save = json!({ "base_revision": 1, "document": changed });
    let (status, _, _) = send(
        &app,
        Method::PUT,
        &format!("{base}/{id}"),
        save,
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, conflict, _) = send(&app, Method::POST, base, new, None, Some(&token)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["data"]["revisions"][1]["revision"], 2);
}

#[tokio::test]
async fn starting_connects_spends_no_sign_in_attempts_and_has_its_own_limit() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    // More connects than sign-in attempts may come at once.
    let mut code = String::new();
    for _ in 0..8 {
        let (status, started, _) = send(
            &app,
            Method::POST,
            "/api/auth/studio/connect",
            json!({"client_name": "\u{202E}caM\u{202C} Observatory\u{200B}"}),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{started}");
        code = started["data"]["user_code"].as_str().unwrap().to_string();
    }
    let (status, refused, _) = send(
        &app,
        Method::POST,
        "/api/auth/studio/connect",
        json!({"client_name": "Mac"}),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{refused}");
    // A person still signs in, and the approval page shows the computer's
    // name without its bidirectional overrides.
    let cookie = login(&app, "editor").await;
    let (status, shown, _) = send(
        &app,
        Method::GET,
        &format!("/api/auth/studio/approve?code={code}"),
        Value::Null,
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    assert_eq!(shown["data"]["client_name"], "caM Observatory");
}

#[tokio::test]
async fn a_document_of_psf_guard_steps_reads_as_color_processing() {
    use psf_guard_stack_preview::color::StackColorRole;
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    let (token, _) = connected(&app, "editor").await;
    let processing: psf_guard_stack_preview::color::StackColorProcessing =
        serde_json::from_str(psf_guard_studio_pictures::processing_setups::DEFAULT_COLOR_SETTINGS)
            .unwrap();
    let document = psf_guard_stack_preview::studio_flow::document_from_processing(
        "Nebula",
        &processing,
        &[
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ],
    )
    .unwrap();
    let base = "/api/db/test/studio-documents";
    let new = json!({
        "name": "Nebula", "project_id": 11, "target_id": 17,
        "document": serde_json::from_str::<Value>(&document.to_json()).unwrap(),
    });
    let (_, created, _) = send(&app, Method::POST, base, new, None, Some(&token)).await;
    let id = created["data"]["id"].as_str().unwrap().to_string();
    let (status, read, _) = send(
        &app,
        Method::GET,
        &format!("{base}/{id}/processing"),
        Value::Null,
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(
        read["data"],
        serde_json::to_value(&processing).unwrap(),
        "the setup the document came from"
    );
}

#[tokio::test]
async fn an_editor_renames_a_document_without_a_new_revision_and_a_viewer_cannot() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(&directory);
    let (token, _) = connected(&app, "editor").await;
    let base = "/api/db/test/studio-documents";
    let (status, created, _) =
        send(&app, Method::POST, base, new_document(), None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    let id = created["data"]["id"].as_str().unwrap().to_string();
    let (status, renamed, _) = send(
        &app,
        Method::PATCH,
        &format!("{base}/{id}"),
        json!({ "name": "  Nebula, Ha blend  " }),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["data"]["name"], "Nebula, Ha blend");
    assert_eq!(renamed["data"]["revision"], 1, "a rename adds no revision");
    // An empty name is refused.
    let (status, _, _) = send(
        &app,
        Method::PATCH,
        &format!("{base}/{id}"),
        json!({ "name": "  " }),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (viewer, _) = connected(&app, "viewer").await;
    let (status, _, _) = send(
        &app,
        Method::PATCH,
        &format!("{base}/{id}"),
        json!({ "name": "Mine now" }),
        None,
        Some(&viewer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// A server that lets a person change folders, with the test database in
/// its registry as a started server has it.
fn managed_app(directory: &tempfile::TempDir) -> (Router, Arc<AppState>) {
    let (app, state) = app_and_state(directory);
    std::fs::write(
        directory.path().join("config.json"),
        json!({
            "schema_version": 2,
            "databases": [{
                "id": "test",
                "name": "Test rig",
                "db_path": ":memory:",
                "image_dirs": ["/images"]
            }]
        })
        .to_string(),
    )
    .unwrap();
    state.access.set_database_management(true);
    (app, state)
}

/// Waits for the database's folder move to end, and answers the folder
/// status after it.
async fn move_ended(app: &Router, cookie: &str) -> Value {
    for _ in 0..500 {
        let (status, home, _) = send(
            app,
            Method::GET,
            "/api/db/test/studio-home",
            Value::Null,
            Some(cookie),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{home}");
        if home["data"]["move"]["state"] != "running" {
            return home["data"].clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the move did not end");
}

/// A picture with a file a layer shows, a preview and an export, saved by
/// PSF Studio. Returns the document id and the layer file's hash.
async fn saved_picture(app: &Router, token: &str) -> (String, String) {
    let base = "/api/db/test/studio-documents";
    let layer = b"an image a layer shows";
    let layer_sha = sha256(layer);
    let exported = b"an exported picture";
    let export_sha = sha256(exported);
    let small = b"a small image";
    let preview_sha = sha256(small);
    for (sha, bytes) in [
        (&layer_sha, &layer[..]),
        (&export_sha, &exported[..]),
        (&preview_sha, &small[..]),
    ] {
        assert_eq!(
            upload(app, &format!("{base}/files/{sha}"), bytes, token).await,
            StatusCode::OK
        );
    }
    let mut new = new_document();
    // A role this server has no list for.
    new["files"] =
        json!([{ "role": "layer:7f3a/image", "sha256": layer_sha, "name": "nebula.tif" }]);
    new["preview"] = json!(preview_sha);
    let (status, created, _) = send(app, Method::POST, base, new, None, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["data"]["id"].as_str().unwrap().to_string();
    let (status, exported, _) = send(
        app,
        Method::POST,
        &format!("{base}/{id}/exports"),
        json!({ "sha256": export_sha, "revision": 1, "name": "Nebula.tif", "format": "tif" }),
        None,
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{exported}");
    (id, layer_sha)
}

async fn file_bytes(app: &Router, sha: &str, token: &str) -> (StatusCode, Vec<u8>) {
    let request = Request::builder()
        .uri(format!("/api/db/test/studio-documents/files/{sha}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, bytes.to_vec())
}

fn registry_entry(directory: &tempfile::TempDir) -> Value {
    let registry: Value =
        serde_json::from_slice(&std::fs::read(directory.path().join("config.json")).unwrap())
            .unwrap();
    registry["databases"][0].clone()
}

#[tokio::test]
async fn studio_files_move_to_a_chosen_folder_and_are_served_from_it() {
    let directory = tempfile::tempdir().unwrap();
    let (app, _state) = managed_app(&directory);
    let (token, _) = connected(&app, "editor").await;
    let editor = login(&app, "editor").await;
    let (id, layer_sha) = saved_picture(&app, &token).await;
    let home = "/api/db/test/studio-home";
    let post = |route: &str, body: Value, cookie: &str| {
        let (app, cookie, uri) = (app.clone(), cookie.to_string(), format!("{home}/{route}"));
        async move {
            let (status, value, _) =
                send(&app, Method::POST, &uri, body, Some(&cookie), None).await;
            (status, value)
        }
    };

    // With nothing chosen, the files are beside the registry, as before.
    let default_folder = directory.path().join("studio-documents").join("test");
    let (status, before, _) = send(&app, Method::GET, home, Value::Null, Some(&editor), None).await;
    assert_eq!(status, StatusCode::OK, "{before}");
    let before = &before["data"];
    assert_eq!(before["folder"], default_folder.display().to_string());
    assert_eq!(before["is_default"], true);
    assert_eq!(before["can_change"], true);
    assert_eq!(before["usage"]["pictures"], 1);
    assert_eq!(before["usage"]["exports"], 1);
    assert_eq!(before["usage"]["files"], 3);
    assert!(before["move"].is_null());

    // A folder that cannot be used is refused, with the folder and why.
    let (status, refused) = post("preview", json!({ "folder": "studio/files" }), &editor).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = refused["error"].as_str().unwrap();
    assert!(
        message.contains("studio/files") && message.contains("not an absolute path"),
        "{message}"
    );
    let blocker = directory.path().join("a-file");
    std::fs::write(&blocker, b"x").unwrap();
    let below = blocker.join("studio");
    let (status, refused) = post("move", json!({ "folder": below }), &editor).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = refused["error"].as_str().unwrap();
    assert!(message.contains(&below.display().to_string()), "{message}");
    assert!(message.contains("cannot create it"), "{message}");
    let inside = default_folder.join("inner");
    let (status, refused) = post("preview", json!({ "folder": inside }), &editor).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .contains("inside the folder in use"));

    // The preview counts what would move and writes nothing.
    let chosen = directory.path().join("tank").join("studio");
    let (status, preview) = post("preview", json!({ "folder": chosen }), &editor).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let preview = &preview["data"];
    // The record, one revision and three files.
    assert_eq!(preview["files"], 5);
    assert_eq!(preview["pictures"], 1);
    assert_eq!(preview["bytes"], before["usage"]["bytes"]);
    assert_eq!(preview["conflicts"], 0);
    assert_eq!(preview["enough_space"], true);
    assert!(!directory.path().join("tank").exists());

    // PSF Studio's own connection and a viewer cannot move the files.
    let (status, _, _) = send(
        &app,
        Method::POST,
        &format!("{home}/move"),
        json!({ "folder": chosen }),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let viewer = login(&app, "viewer").await;
    let (status, _) = post("move", json!({ "folder": chosen }), &viewer).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!chosen.exists());

    // The move, then everything is served from the new folder.
    let (status, started) = post("move", json!({ "folder": chosen }), &editor).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let after = move_ended(&app, &editor).await;
    assert!(after["move"].is_null(), "{after}");
    assert!(after["last_error"].is_null(), "{after}");
    assert_eq!(after["folder"], chosen.display().to_string());
    assert_eq!(after["is_default"], false);
    assert_eq!(after["usage"], before["usage"]);
    assert!(!default_folder.exists(), "the old folder is removed");
    assert!(chosen.join(&id).join("record.json").is_file());
    assert!(!directory
        .path()
        .join("studio-documents")
        .join("test.move.jsonl")
        .exists());
    assert_eq!(
        registry_entry(&directory)["studio_dir"],
        chosen.display().to_string()
    );

    let base = "/api/db/test/studio-documents";
    let (status, record, _) = send(
        &app,
        Method::GET,
        &format!("{base}/{id}"),
        Value::Null,
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // The record gives each file's role and name beside its hash.
    let file = &record["data"]["revisions"][0]["files"][0];
    assert_eq!(file["role"], "layer:7f3a/image");
    assert_eq!(file["name"], "nebula.tif");
    assert_eq!(file["sha256"], layer_sha);
    assert_eq!(record["data"]["exports"][0]["name"], "Nebula.tif");
    let (status, bytes) = file_bytes(&app, &layer_sha, &token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"an image a layer shows");
    let export_sha = record["data"]["exports"][0]["sha256"].as_str().unwrap();
    assert_eq!(file_bytes(&app, export_sha, &token).await.0, StatusCode::OK);
    let preview_sha = record["data"]["revisions"][0]["preview"].as_str().unwrap();
    assert_eq!(
        file_bytes(&app, preview_sha, &token).await.0,
        StatusCode::OK
    );
    let (status, revision, _) = send(
        &app,
        Method::GET,
        &format!("{base}/{id}/revisions/1"),
        Value::Null,
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revision["name"], "Nebula");
    // A save after the move lands in the new folder.
    let (status, saved, _) = send(
        &app,
        Method::PUT,
        &format!("{base}/{id}"),
        json!({ "base_revision": 1, "document": document() }),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(chosen.join(&id).join("revisions").join("2.json").is_file());

    // Moving to the folder in use is refused; a blank folder is the
    // default one, and moving there clears the setting.
    let (status, _) = post("move", json!({ "folder": chosen }), &editor).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, back) = post("move", json!({ "folder": "" }), &editor).await;
    assert_eq!(status, StatusCode::OK, "{back}");
    let after = move_ended(&app, &editor).await;
    assert_eq!(after["is_default"], true, "{after}");
    assert!(default_folder
        .join(&id)
        .join("revisions")
        .join("2.json")
        .is_file());
    assert!(registry_entry(&directory).get("studio_dir").is_none());
    assert_eq!(file_bytes(&app, &layer_sha, &token).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_server_without_database_management_shows_the_folder_and_moves_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let (app, state) = managed_app(&directory);
    state.access.set_database_management(false);
    let editor = login(&app, "editor").await;
    let home = "/api/db/test/studio-home";
    let (status, shown, _) = send(&app, Method::GET, home, Value::Null, Some(&editor), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown["data"]["can_change"], false);
    let chosen = directory.path().join("tank");
    for route in ["preview", "move", "move/stop", "move/undo"] {
        let (status, _, _) = send(
            &app,
            Method::POST,
            &format!("{home}/{route}"),
            json!({ "folder": chosen }),
            Some(&editor),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{route}");
    }
    assert!(!chosen.exists());
}

#[tokio::test]
async fn a_move_never_overwrites_a_file_and_a_stopped_move_is_undone_or_finished() {
    let directory = tempfile::tempdir().unwrap();
    let (app, state) = managed_app(&directory);
    let (token, _) = connected(&app, "editor").await;
    let editor = login(&app, "editor").await;
    let (id, layer_sha) = saved_picture(&app, &token).await;
    let home = "/api/db/test/studio-home";
    let default_folder = directory.path().join("studio-documents").join("test");
    let post = |route: &str, body: Value| {
        let (app, editor, uri) = (app.clone(), editor.clone(), format!("{home}/{route}"));
        async move {
            let (status, value, _) =
                send(&app, Method::POST, &uri, body, Some(&editor), None).await;
            (status, value)
        }
    };

    // The chosen folder already holds another record of that name.
    let taken = directory.path().join("taken");
    std::fs::create_dir_all(taken.join(&id)).unwrap();
    std::fs::write(taken.join(&id).join("record.json"), b"{}").unwrap();
    let (status, preview) = post("preview", json!({ "folder": taken })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(preview["data"]["conflicts"], 1);
    assert_eq!(
        preview["data"]["conflicting_files"][0],
        format!("{id}/record.json")
    );
    let (status, refused) = post("move", json!({ "folder": taken })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .contains("never overwritten"));
    assert_eq!(
        std::fs::read(taken.join(&id).join("record.json")).unwrap(),
        b"{}"
    );
    let journal_path = directory
        .path()
        .join("studio-documents")
        .join("test.move.jsonl");
    assert!(!journal_path.exists());
    assert!(default_folder.join(&id).join("record.json").is_file());

    // A move that stopped after two files, as a server stopped part way
    // leaves it.
    let chosen = directory.path().join("tank").join("studio");
    let stop_part_way = || {
        let mut journal = psf_guard_studio_pictures::studio_home::Journal::begin(
            &journal_path,
            &default_folder,
            &chosen,
            100,
        )
        .unwrap();
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() > 2
        };
        assert_eq!(
            psf_guard_studio_pictures::studio_home::copy(&mut journal, &stop, &mut |_| {}).unwrap(),
            psf_guard_studio_pictures::studio_home::Copied::Stopped
        );
    };
    stop_part_way();
    let (_, stopped, _) = send(&app, Method::GET, home, Value::Null, Some(&editor), None).await;
    let stopped = &stopped["data"];
    assert_eq!(stopped["move"]["state"], "stopped");
    assert_eq!(stopped["move"]["can_undo"], true);
    assert_eq!(stopped["move"]["done_files"], 2);
    assert_eq!(stopped["move"]["to"], chosen.display().to_string());
    assert_eq!(stopped["folder"], default_folder.display().to_string());
    // Meanwhile the old folder serves the whole picture, and takes saves.
    assert_eq!(file_bytes(&app, &layer_sha, &token).await.0, StatusCode::OK);
    let (status, _, _) = send(
        &app,
        Method::PUT,
        &format!("/api/db/test/studio-documents/{id}"),
        json!({ "base_revision": 1, "document": document() }),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Another folder cannot be chosen until the stopped move is settled.
    let elsewhere = directory.path().join("elsewhere");
    let (status, refused) = post("move", json!({ "folder": elsewhere })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .contains("Finish or undo"));

    // Undo removes what the move copied; the old folder is untouched.
    let (status, undone) = post("move/undo", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{undone}");
    assert!(undone["data"]["move"].is_null());
    assert!(undone["data"]["last_note"]
        .as_str()
        .unwrap()
        .contains("removed the 2 files"));
    assert!(!journal_path.exists());
    assert!(!chosen.join(&id).exists());
    assert!(default_folder
        .join(&id)
        .join("revisions")
        .join("2.json")
        .is_file());

    // Stopped again, then finished: the save made meanwhile moves too.
    stop_part_way();
    let (status, started) = post("move", json!({ "folder": chosen })).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let after = move_ended(&app, &editor).await;
    assert!(after["move"].is_null(), "{after}");
    assert_eq!(after["folder"], chosen.display().to_string());
    assert!(chosen.join(&id).join("revisions").join("2.json").is_file());
    assert!(!default_folder.exists());
    assert_eq!(file_bytes(&app, &layer_sha, &token).await.0, StatusCode::OK);
    assert!(!state
        .studio
        .home_moves
        .is_running(&DatabaseId::from("test")));
}

#[tokio::test]
async fn a_save_is_refused_while_the_files_move_and_reads_go_on() {
    let directory = tempfile::tempdir().unwrap();
    let (app, state) = managed_app(&directory);
    let (token, _) = connected(&app, "editor").await;
    let (id, layer_sha) = saved_picture(&app, &token).await;
    let default_folder = directory.path().join("studio-documents").join("test");
    let chosen = directory.path().join("tank");
    // A move that is copying, as its runner marks it.
    assert!(state.studio.home_moves.begin(
        &DatabaseId::from("test"),
        &default_folder,
        &chosen,
        psf_guard_studio_pictures::home_moves::MoveStage::Copying
    ));
    let base = "/api/db/test/studio-documents";
    let (status, refused, _) = send(
        &app,
        Method::PUT,
        &format!("{base}/{id}"),
        json!({ "base_revision": 1, "document": document() }),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let message = refused["error"].as_str().unwrap();
    assert!(
        message.contains("being moved") && message.contains("save again"),
        "{message}"
    );
    assert_eq!(
        upload(
            &app,
            &format!("{base}/files/{}", sha256(b"new")),
            b"new",
            &token
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let (status, _, _) = send(
        &app,
        Method::GET,
        &format!("{base}/{id}"),
        Value::Null,
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(file_bytes(&app, &layer_sha, &token).await.0, StatusCode::OK);
    assert!(!default_folder
        .join(&id)
        .join("revisions")
        .join("2.json")
        .exists());
}
