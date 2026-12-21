use axum::{
    body::Body,
    http::{
        header::{CACHE_CONTROL, COOKIE},
        Method, Request, StatusCode,
    },
    middleware,
    routing::{get, post},
    Router,
};
use http_body_util::BodyExt;
use psf_guard_auth::users;
use psf_guard_auth::ServerAuth;
use psf_guard_core::{
    auth_registry::{AccessRole, AuthRegistry, AuthUserRecord},
    config::ServerAuthConfig,
};
use psf_guard_server::{databases::exposure_groups, handlers, state::AppState};
use psf_guard_stack_preview::calibration_masters;
use psf_guard_sync::flat_history;
use rusqlite::Connection;
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

fn auth_config() -> ServerAuthConfig {
    ServerAuthConfig {
        session_hours: Some(1),
        secure_cookie: Some(false),
        allow_read_only_compute: false,
    }
}

fn auth_registry() -> AuthRegistry {
    let mut registry = AuthRegistry::default();
    registry
        .add(
            AuthUserRecord::new("viewer", AccessRole::ReadOnly, "viewer-secret").unwrap(),
            false,
        )
        .unwrap();
    registry
        .add(
            AuthUserRecord::new("editor", AccessRole::ReadWrite, "editor-secret").unwrap(),
            false,
        )
        .unwrap();
    registry
}

fn app() -> Router {
    app_with_auth(auth_config())
}

fn app_with_auth(config: ServerAuthConfig) -> Router {
    app_with_management(config, true)
}

fn app_with_management(config: ServerAuthConfig, allow_management: bool) -> Router {
    // A catalog with one project, for the routes that edit its rows.
    let catalog = Connection::open_in_memory().unwrap();
    psf_stacking::ts_schema::apply_schema(&catalog).unwrap();
    catalog
        .execute(
            "INSERT INTO project (Id, profileId, name, guid) VALUES (1, 'p', 'M42', 'pg')",
            [],
        )
        .unwrap();
    let state = Arc::new(AppState::new_for_test(catalog));
    state.access.set_server_auth(Some(
        ServerAuth::from_sources(Some(&config), &auth_registry(), 3000)
            .unwrap()
            .unwrap(),
    ));
    state.access.set_database_management(allow_management);

    let api = Router::new()
        .route("/auth/status", get(psf_guard_auth::status::<AppState>))
        .route("/auth/login", post(psf_guard_auth::login::<AppState>))
        .route("/auth/logout", post(psf_guard_auth::logout::<AppState>))
        .route("/info", get(handlers::get_server_info))
        .route(
            "/db/{db_id}/organization/preview",
            post(psf_guard_catalog::organization::preview),
        )
        .route(
            "/db/{db_id}/organization/apply",
            post(psf_guard_catalog::organization::apply::<AppState>),
        )
        .route(
            "/db/{db_id}/projects/{project_id}/processing-settings",
            get(exposure_groups::get_project_settings)
                .put(exposure_groups::update_project_settings),
        )
        .route(
            "/db/{db_id}/flat-history/invalidate",
            post(flat_history::invalidate),
        )
        .route(
            "/db/{db_id}/stack-previews/calibration-masters/generation-status",
            post(calibration_masters::post_generation_status),
        )
        .route(
            "/catalog",
            get(|| async { "catalog" }).put(|| async { "changed" }),
        )
        .route(
            "/sync/v1/capabilities",
            post(|| async { "remote bearer route" }),
        )
        .route(
            "/images/{image_id}/astrometry",
            post(|| async { "derived result" }),
        )
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            psf_guard_server::authorize_api,
        ))
        .with_state(state);

    Router::new().nest("/api", api)
}

/// A server with no user accounts. `anonymous_access_trusted` is what a
/// loopback bind sets at startup; a routable bind sets it false.
fn app_without_users(anonymous_access_trusted: bool) -> Router {
    let state = Arc::new(AppState::new_for_test(
        Connection::open_in_memory().unwrap(),
    ));
    state.access.set_anonymous_trusted(anonymous_access_trusted);
    state.access.set_database_management(true);

    let api = Router::new()
        .route("/auth/status", get(psf_guard_auth::status::<AppState>))
        .route("/auth/login", post(psf_guard_auth::login::<AppState>))
        .route("/info", get(handlers::get_server_info))
        .route(
            "/databases/create",
            post(|| async { "registered a database" }),
        )
        .route("/images", get(|| async { "catalog" }))
        .route(
            "/sync/v1/capabilities",
            post(|| async { "remote bearer route" }),
        )
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            psf_guard_server::authorize_api,
        ))
        .with_state(state);

    Router::new().nest("/api", api)
}

fn user_management_app(directory: &tempfile::TempDir) -> Router {
    let database_registry_path = directory.path().join("config.json");
    let auth_registry_path = AuthRegistry::path_for_database_registry(&database_registry_path);
    let registry = auth_registry();
    registry.save(&auth_registry_path).unwrap();
    let config = ServerAuthConfig {
        session_hours: Some(1),
        secure_cookie: Some(false),
        allow_read_only_compute: false,
    };
    let auth = ServerAuth::from_sources(Some(&config), &registry, 3000)
        .unwrap()
        .unwrap();
    let state = Arc::new(AppState::new_for_test(
        Connection::open_in_memory().unwrap(),
    ));
    state.access.set_server_auth(Some(auth));
    state.registry.set_path(Some(database_registry_path));

    let api = Router::new()
        .route("/auth/status", get(psf_guard_auth::status::<AppState>))
        .route("/auth/login", post(psf_guard_auth::login::<AppState>))
        .route("/auth/logout", post(psf_guard_auth::logout::<AppState>))
        .route(
            "/auth/users",
            get(users::list_users::<AppState>).post(users::create_user::<AppState>),
        )
        .route(
            "/auth/users/{username}",
            axum::routing::put(users::update_user::<AppState>)
                .delete(users::remove_user::<AppState>),
        )
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            psf_guard_server::authorize_api,
        ))
        .with_state(state);
    Router::new().nest("/api", api)
}

async fn put_settings(app: &Router, cookie: &str, body: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::PUT)
        .uri("/api/db/test/projects/1/processing-settings")
        .header(COOKIE, cookie)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, _, body) = json(app, request).await;
    (status, body)
}

#[tokio::test]
async fn project_settings_take_an_editor_not_database_management() {
    // Grouping and the remembered process folder are catalog rows; the
    // folder is one name below the operator's process directory, cleaned
    // when masters are saved.
    let body = r#"{"split_exposure_groups":false,"process_folder":"m31"}"#;
    let app = app_with_management(auth_config(), false);
    let (_, viewer, _) = login(&app, "viewer", "viewer-secret").await;
    assert_eq!(
        put_settings(&app, &viewer, body).await.0,
        StatusCode::FORBIDDEN
    );
    let (_, editor, _) = login(&app, "editor", "editor-secret").await;
    let (status, response) = put_settings(&app, &editor, body).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["data"]["process_folder"], "m31");
}

#[tokio::test]
async fn organization_takes_an_editor_not_database_management() {
    // Moving targets and exposures edits catalog rows. The editor's
    // requests reach the handlers, which find no such targets.
    for (username, password) in [("viewer", "viewer-secret"), ("editor", "editor-secret")] {
        let app = app_with_management(auth_config(), false);
        let (_, cookie, _) = login(&app, username, password).await;
        let operation = serde_json::json!({
            "kind": "merge_targets", "source_target_id": 1, "destination_target_id": 2,
        });
        for (action, body) in [
            ("preview", operation.clone()),
            (
                "apply",
                serde_json::json!({ "operation": operation, "expected_fingerprint": "a".repeat(64) }),
            ),
        ] {
            let request = Request::builder()
                .method(Method::POST)
                .uri(format!("/api/db/test/organization/{action}"))
                .header(COOKIE, &cookie)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let (status, _, body) = json(&app, request).await;
            if username == "viewer" {
                assert_eq!(status, StatusCode::FORBIDDEN, "{action}: {body}");
            } else {
                assert_ne!(status, StatusCode::FORBIDDEN, "{action}: {body}");
            }
        }
    }
}

#[tokio::test]
async fn flat_history_invalidation_takes_an_editor_not_database_management() {
    // Invalidating coverage edits catalog rows, as grading does. The
    // database-management gate guards paths a client names. The editor's
    // request reaches the handler, which finds no such record.
    for (username, password, expected) in [
        ("viewer", "viewer-secret", StatusCode::FORBIDDEN),
        ("editor", "editor-secret", StatusCode::NOT_FOUND),
    ] {
        let app = app_with_management(auth_config(), false);
        let (_, cookie, _) = login(&app, username, password).await;
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/db/test/flat-history/invalidate")
            .header(COOKIE, &cookie)
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::json!({
                    "record_ids": ["11111111-1111-4111-8111-111111111111"],
                    "reason": "Flat panel reflection",
                })
                .to_string(),
            ))
            .unwrap();
        let (status, _, body) = json(&app, request).await;
        assert_eq!(status, expected, "{username}: {body}");
    }
}

#[tokio::test]
async fn viewer_compute_is_separate_from_read_access() {
    let app = app();
    let (_, viewer_cookie, _) = login(&app, "viewer", "viewer-secret").await;
    let compute = Request::builder()
        .method(Method::POST)
        .uri("/api/images/12/astrometry")
        .header(COOKIE, &viewer_cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(compute).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let poll = Request::builder()
        .method(Method::POST)
        .uri("/api/db/test/stack-previews/calibration-masters/generation-status")
        .header(COOKIE, &viewer_cookie)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"requests":[]}"#))
        .unwrap();
    let (status, _, body) = json(&app, poll).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["statuses"], serde_json::json!([]));

    let mut config = auth_config();
    config.allow_read_only_compute = true;
    let trusted_app = app_with_auth(config);
    let (_, trusted_viewer_cookie, _) = login(&trusted_app, "viewer", "viewer-secret").await;
    let compute = Request::builder()
        .method(Method::POST)
        .uri("/api/images/12/astrometry")
        .header(COOKIE, trusted_viewer_cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        trusted_app.oneshot(compute).await.unwrap().status(),
        StatusCode::OK
    );
}

async fn json(app: &Router, request: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, headers, value)
}

async fn login(app: &Router, username: &str, password: &str) -> (StatusCode, String, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::json!({ "username": username, "password": password }).to_string(),
        ))
        .unwrap();
    let (status, headers, json) = json(app, request).await;
    let cookie = headers
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .to_string();
    (status, cookie, json)
}

#[tokio::test]
async fn login_status_and_logout_use_an_http_only_session_cookie() {
    let app = app();
    let unauthenticated = Request::builder()
        .uri("/api/auth/status")
        .body(Body::empty())
        .unwrap();
    let (_, headers, status) = json(&app, unauthenticated).await;
    assert_eq!(headers[CACHE_CONTROL], "no-store");
    assert_eq!(status["data"]["authenticated"], false);

    let (status, cookie, login) = login(&app, "viewer", "viewer-secret").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(login["data"]["role"], "read_only");
    assert_eq!(login["data"]["can_compute"], false);
    assert!(cookie.starts_with("psf_guard_session_3000="));

    let authenticated = Request::builder()
        .uri("/api/auth/status")
        .header(COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let (_, _, status) = json(&app, authenticated).await;
    assert_eq!(status["data"]["authenticated"], true);
    assert_eq!(status["data"]["username"], "viewer");

    let logout = Request::builder()
        .method(Method::POST)
        .uri("/api/auth/logout")
        .header(COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let (status, headers, _) = json(&app, logout).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(headers
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .contains("Max-Age=0"));
}

#[tokio::test]
async fn automatic_cookie_policy_keeps_a_direct_http_browser_session() {
    let mut config = auth_config();
    config.secure_cookie = None;
    let app = app_with_auth(config);
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/auth/login")
        .header("host", "guard.local:3000")
        .header("origin", "http://guard.local:3000")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::json!({
                "username": "viewer",
                "password": "viewer-secret"
            })
            .to_string(),
        ))
        .unwrap();

    let (status, headers, body) = json(&app, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["authenticated"], true);
    let set_cookie = headers["set-cookie"].to_str().unwrap();
    assert!(set_cookie.starts_with("psf_guard_session_3000="));
    assert!(!set_cookie.contains("; Secure"));

    let cookie = set_cookie.split(';').next().unwrap();
    let status_request = Request::builder()
        .uri("/api/auth/status")
        .header(COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        json(&app, status_request).await.2["data"]["authenticated"],
        true
    );
}

#[tokio::test]
async fn automatic_cookie_policy_keeps_https_and_untrusted_origins_secure() {
    for origin in ["https://guard.local", "http://other.local"] {
        let mut config = auth_config();
        config.secure_cookie = None;
        let app = app_with_auth(config);
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/auth/login")
            .header("host", "guard.local")
            .header("origin", origin)
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::json!({
                    "username": "viewer",
                    "password": "viewer-secret"
                })
                .to_string(),
            ))
            .unwrap();

        let (status, headers, _) = json(&app, request).await;
        assert_eq!(status, StatusCode::OK);
        assert!(headers["set-cookie"].to_str().unwrap().contains("; Secure"));
    }
}

#[tokio::test]
async fn viewer_reads_but_editor_writes() {
    let app = app();
    let (_, viewer_cookie, _) = login(&app, "viewer", "viewer-secret").await;
    let read = Request::builder()
        .uri("/api/catalog")
        .header(COOKIE, &viewer_cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(read).await.unwrap().status(),
        StatusCode::OK
    );
    let viewer_info = Request::builder()
        .uri("/api/info")
        .header(COOKIE, &viewer_cookie)
        .body(Body::empty())
        .unwrap();
    let (_, headers, viewer_info) = json(&app, viewer_info).await;
    assert_eq!(headers[CACHE_CONTROL], "private");
    assert_eq!(viewer_info["data"]["allow_database_management"], false);

    let write = Request::builder()
        .method(Method::PUT)
        .uri("/api/catalog")
        .header(COOKIE, viewer_cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(write).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let (_, editor_cookie, _) = login(&app, "editor", "editor-secret").await;
    let editor_info = Request::builder()
        .uri("/api/info")
        .header(COOKIE, &editor_cookie)
        .body(Body::empty())
        .unwrap();
    let (_, _, editor_info) = json(&app, editor_info).await;
    assert_eq!(editor_info["data"]["allow_database_management"], true);

    let write = Request::builder()
        .method(Method::PUT)
        .uri("/api/catalog")
        .header(COOKIE, editor_cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(write).await.unwrap().status(), StatusCode::OK);
}

#[tokio::test]
async fn protected_api_challenges_but_remote_bearer_routes_stay_separate() {
    let app = app();
    let protected = Request::builder()
        .uri("/api/catalog")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(protected).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    let bad_login = login(&app, "viewer", "wrong").await;
    assert_eq!(bad_login.0, StatusCode::UNAUTHORIZED);

    let remote = Request::builder()
        .method(Method::POST)
        .uri("/api/sync/v1/capabilities")
        .header("authorization", "Bearer remote-key")
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(remote).await.unwrap().status(), StatusCode::OK);
}

#[tokio::test]
async fn a_network_server_without_users_answers_nobody_but_its_api_keys() {
    let app = app_without_users(false);

    for (method, uri) in [
        (Method::GET, "/api/images"),
        (Method::GET, "/api/info"),
        (Method::POST, "/api/databases/create"),
    ] {
        let request = Request::builder()
            .method(method.clone())
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let (status, headers, body) = json(&app, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(headers[CACHE_CONTROL], "no-store");
        assert!(body["error"]
            .as_str()
            .unwrap()
            .contains("psf-guard users add"));
    }

    // The login page can still ask what this server wants, and hears that it
    // wants a login it cannot give.
    let status_request = Request::builder()
        .uri("/api/auth/status")
        .body(Body::empty())
        .unwrap();
    let (status, _, body) = json(&app, status_request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["authentication_required"], true);
    assert_eq!(body["data"]["authenticated"], false);

    // Signing in cannot invent an account.
    assert_eq!(
        login(&app, "editor", "editor-secret").await.0,
        StatusCode::UNAUTHORIZED
    );

    // Keys carry their own proof, so remote sync and upload keep working.
    let remote = Request::builder()
        .method(Method::POST)
        .uri("/api/sync/v1/capabilities")
        .header("authorization", "Bearer remote-key")
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(remote).await.unwrap().status(), StatusCode::OK);
}

#[tokio::test]
async fn a_loopback_server_without_users_stays_open_to_its_own_machine() {
    let app = app_without_users(true);

    let create = Request::builder()
        .method(Method::POST)
        .uri("/api/databases/create")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(create).await.unwrap().status(),
        StatusCode::OK
    );

    let info = Request::builder()
        .uri("/api/info")
        .body(Body::empty())
        .unwrap();
    let (status, _, info) = json(&app, info).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info["data"]["allow_database_management"], true);

    let auth_status = Request::builder()
        .uri("/api/auth/status")
        .body(Body::empty())
        .unwrap();
    let (_, _, auth_status) = json(&app, auth_status).await;
    assert_eq!(auth_status["data"]["authentication_required"], false);
    assert_eq!(auth_status["data"]["role"], "read_write");
}

#[tokio::test]
async fn editor_manages_all_hashed_users_live() {
    let directory = tempfile::tempdir().unwrap();
    let app = user_management_app(&directory);
    let (_, viewer_cookie, _) = login(&app, "viewer", "viewer-secret").await;
    let viewer_list = Request::builder()
        .uri("/api/auth/users")
        .header(COOKIE, viewer_cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(viewer_list).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let (_, editor_cookie, _) = login(&app, "editor", "editor-secret").await;
    let list = Request::builder()
        .uri("/api/auth/users")
        .header(COOKIE, &editor_cookie)
        .body(Body::empty())
        .unwrap();
    let (_, _, list) = json(&app, list).await;
    assert_eq!(list["data"][0]["username"], "editor");
    assert_eq!(list["data"][1]["username"], "viewer");

    let create = Request::builder()
        .method(Method::POST)
        .uri("/api/auth/users")
        .header(COOKIE, &editor_cookie)
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::json!({
                "username": "guest",
                "role": "read_only",
                "email": "guest@example.com",
                "password": "guest-password"
            })
            .to_string(),
        ))
        .unwrap();
    let (status, _, created) = json(&app, create).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["data"][1]["email"], "guest@example.com");
    let (_, guest_cookie, _) = login(&app, "guest", "guest-password").await;
    assert!(!guest_cookie.is_empty());

    let update_email = Request::builder()
        .method(Method::PUT)
        .uri("/api/auth/users/guest")
        .header(COOKIE, &editor_cookie)
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::json!({
                "role": "read_only",
                "email": "updated-guest@example.com"
            })
            .to_string(),
        ))
        .unwrap();
    let (status, _, updated) = json(&app, update_email).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["data"][1]["email"], "updated-guest@example.com");
    let existing_session = Request::builder()
        .uri("/api/auth/status")
        .header(COOKIE, &guest_cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        json(&app, existing_session).await.2["data"]["authenticated"],
        true
    );

    let update = Request::builder()
        .method(Method::PUT)
        .uri("/api/auth/users/guest")
        .header(COOKIE, &editor_cookie)
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::json!({
                "role": "read_write",
                "password": "new-guest-password"
            })
            .to_string(),
        ))
        .unwrap();
    let (status, _, updated) = json(&app, update).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["data"][1]["email"], "updated-guest@example.com");
    let old_session = Request::builder()
        .uri("/api/auth/status")
        .header(COOKIE, guest_cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        json(&app, old_session).await.2["data"]["authenticated"],
        false
    );
    assert_eq!(
        login(&app, "guest", "guest-password").await.0,
        StatusCode::UNAUTHORIZED
    );
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        login(&app, "guest", "new-guest-password").await.0,
        StatusCode::OK
    );

    let remove = Request::builder()
        .method(Method::DELETE)
        .uri("/api/auth/users/guest")
        .header(COOKIE, &editor_cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(json(&app, remove).await.0, StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        login(&app, "guest", "new-guest-password").await.0,
        StatusCode::UNAUTHORIZED
    );

    let remove_self = Request::builder()
        .method(Method::DELETE)
        .uri("/api/auth/users/editor")
        .header(COOKIE, editor_cookie)
        .body(Body::empty())
        .unwrap();
    let (status, _, body) = json(&app, remove_self).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("this session"));
}

/// The whole API with accounts, as the server wires it, over a catalog with
/// one project, with a registry file for the routes that write one.
fn whole_api(directory: &tempfile::TempDir, allow_management: bool) -> Router {
    let catalog = Connection::open_in_memory().unwrap();
    psf_stacking::ts_schema::apply_schema(&catalog).unwrap();
    catalog
        .execute(
            "INSERT INTO project (Id, profileId, name, guid) VALUES (1, 'p', 'M42', 'pg')",
            [],
        )
        .unwrap();
    let state = Arc::new(AppState::new_for_test(catalog));
    state.access.set_server_auth(Some(
        ServerAuth::from_sources(Some(&auth_config()), &auth_registry(), 3000)
            .unwrap()
            .unwrap(),
    ));
    state
        .registry
        .set_path(Some(directory.path().join("config.json")));
    state.access.set_database_management(allow_management);
    Router::new().nest("/api", psf_guard_server::api_router(state))
}

#[tokio::test]
async fn editors_use_the_ungated_tools_without_database_management_and_viewers_cannot() {
    // None of these take a server path from the client: WBPP runs use the
    // PixInsight settings' folders, catalogs install into the configured
    // folder, peers are network addresses, rejects move within an image
    // folder, and the rest edit catalog rows.
    let directory = tempfile::tempdir().unwrap();
    let app = whole_api(&directory, false);
    let (_, viewer, _) = login(&app, "viewer", "viewer-secret").await;
    let (_, editor, _) = login(&app, "editor", "editor-secret").await;
    let requests: Vec<(Method, &str, Option<serde_json::Value>)> = vec![
        (Method::POST, "/api/db/test/guids/fill", None),
        (
            Method::POST,
            "/api/db/test/wbpp/runs",
            Some(serde_json::json!({ "project_id": 1 })),
        ),
        (
            Method::POST,
            "/api/peers",
            Some(serde_json::json!({ "name": "Scope", "base_url": "http://scope.example:3000" })),
        ),
        (Method::POST, "/api/databases/test/pairing-token", None),
        (
            Method::POST,
            "/api/db/test/rejects/removal/preview",
            Some(serde_json::json!({})),
        ),
        (
            Method::PUT,
            "/api/db/test/astrobin/filters",
            Some(serde_json::json!({ "entries": [] })),
        ),
        (
            Method::PUT,
            "/api/db/test/projects/1/processing-settings",
            Some(serde_json::json!({ "split_exposure_groups": false, "process_folder": "m42" })),
        ),
    ];
    for (cookie, viewer_asks) in [(&viewer, true), (&editor, false)] {
        for (method, uri, body) in &requests {
            let mut request = Request::builder()
                .method(method.clone())
                .uri(*uri)
                .header(COOKIE, cookie.as_str());
            let body = match body {
                Some(body) => {
                    request = request.header("content-type", "application/json");
                    Body::from(body.to_string())
                }
                None => Body::empty(),
            };
            let (status, _, response) = json(&app, request.body(body).unwrap()).await;
            if viewer_asks {
                assert_eq!(status, StatusCode::FORBIDDEN, "viewer {uri}: {response}");
            } else {
                let refused = response["error"]
                    .as_str()
                    .is_some_and(|error| error.contains("database management is disabled"));
                assert!(
                    status != StatusCode::FORBIDDEN && !refused,
                    "editor {uri}: {status} {response}"
                );
            }
        }
    }

    // A catalog install starts a real download, so only the viewer's
    // refusal is checked here.
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/astrometry/catalogs/install")
        .header(COOKIE, viewer.as_str())
        .header("content-type", "application/json")
        .body(Body::from(r#"{"preset":"solver_lite"}"#))
        .unwrap();
    assert_eq!(json(&app, request).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn paths_stay_behind_the_gate_and_run_files_take_an_editor() {
    let directory = tempfile::tempdir().unwrap();
    let app = whole_api(&directory, false);
    let (_, viewer, _) = login(&app, "viewer", "viewer-secret").await;
    let (_, editor, _) = login(&app, "editor", "editor-secret").await;
    let send = |cookie: String, method: Method, uri: String, body: serde_json::Value| {
        let app = app.clone();
        async move {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .header(COOKIE, cookie)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            json(&app, request).await
        }
    };
    // A WBPP run folder of the client's choosing is a server path.
    let elsewhere = tempfile::tempdir().unwrap();
    let (status, _, body) = send(
        editor.clone(),
        Method::POST,
        "/api/db/test/wbpp/runs".into(),
        serde_json::json!({ "project_id": 1, "work_root": elsewhere.path() }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"]
        .as_str()
        .unwrap()
        .contains("outside the PixInsight runs folder"));
    // The PixInsight settings name the program and folders: still gated.
    let (status, _, _) = send(
        editor.clone(),
        Method::PUT,
        "/api/settings/pixinsight".into(),
        serde_json::json!({ "binary": "/usr/bin/true" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A run's files are the operator's run folder: a viewer may not read
    // them.
    let (status, _, _) = send(
        viewer,
        Method::GET,
        "/api/db/test/wbpp/runs/current/files/run.log".into(),
        serde_json::Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
