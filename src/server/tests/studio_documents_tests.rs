//! The Studio picture routes (`psf_guard_studio_pictures::document_routes`)
//! on this server, with its rules for a database's Studio folder.

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::server::databases::database_context::DatabaseContext;
use crate::server::state::AppState;
use psf_guard_api::error::AppError;
use psf_guard_studio_pictures::document_routes::{
    create_route, list_route, ListQuery, StudioCatalog,
};
use psf_guard_studio_pictures::studio_documents::{NewDocument, StudioDocuments};
use psf_stacking::ids::DatabaseId;

fn new_document() -> NewDocument {
    serde_json::from_value(serde_json::json!({
        "name": "Nebula",
        "project_id": 11,
        "document": serde_json::from_str::<serde_json::Value>(
            &psf_studio_core::studio::Document::new("Nebula").to_json()
        )
        .unwrap(),
    }))
    .unwrap()
}

/// The route's view of the catalog.
fn catalog(ctx: &DatabaseContext) -> StudioCatalog {
    StudioCatalog {
        id: ctx.id.clone(),
        home: ctx.studio_home.clone(),
    }
}

/// A server whose registry is in `folder`, and its one database.
fn server(folder: &std::path::Path) -> (Arc<AppState>, Arc<DatabaseContext>) {
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    state.registry.set_path(Some(folder.join("config.json")));
    let ctx = state.get_database(&DatabaseId::from("test")).unwrap();
    (state, ctx)
}

async fn list(state: &Arc<AppState>, ctx: &DatabaseContext) -> Result<Response, AppError> {
    list_route(
        State(state.clone()),
        catalog(ctx),
        Query(ListQuery::default()),
    )
    .await
}

async fn create(state: &Arc<AppState>, ctx: &DatabaseContext) -> Result<Response, AppError> {
    create_route(
        State(state.clone()),
        catalog(ctx),
        None,
        Json(new_document()),
    )
    .await
}

fn refusal(result: Result<Response, AppError>) -> String {
    match result {
        Err(AppError::Busy(message)) => message,
        Err(error) => panic!("another error: {}", error.message()),
        Ok(_) => panic!("the request was answered"),
    }
}

#[tokio::test]
async fn a_chosen_folder_that_is_not_there_refuses_a_list_and_a_new_picture() {
    let folder = tempfile::tempdir().unwrap();
    let (state, ctx) = server(folder.path());
    // The folder's drive is not connected: the place it mounts at is
    // there, the folder is not.
    let mount = folder.path().join("drive");
    let chosen = mount.join("studio");
    std::fs::create_dir_all(&mount).unwrap();
    ctx.studio_home.set(Some(chosen.clone()));

    let listed = refusal(list(&state, &ctx).await);
    assert!(listed.contains(&chosen.display().to_string()), "{listed}");
    assert!(listed.contains("connect the drive"), "{listed}");
    let created = refusal(create(&state, &ctx).await);
    assert!(created.contains(&chosen.display().to_string()), "{created}");
    assert_eq!(
        std::fs::read_dir(&mount).unwrap().count(),
        0,
        "no picture is saved below the place the drive mounts at"
    );
    assert_eq!(
        AppError::Busy(listed).into_response().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    // With the drive back, the same requests are answered.
    std::fs::create_dir_all(&chosen).unwrap();
    assert!(list(&state, &ctx).await.is_ok());
    assert!(create(&state, &ctx).await.is_ok());
    assert_eq!(StudioDocuments::at(chosen).usage().unwrap().pictures, 1);
}

#[tokio::test]
async fn the_default_folder_is_made_by_the_first_save() {
    let folder = tempfile::tempdir().unwrap();
    let (state, ctx) = server(folder.path());
    let default = psf_guard_studio_pictures::studio_home::default_folder(
        &folder.path().join("config.json"),
        &DatabaseId::from("test"),
    )
    .unwrap();
    assert!(list(&state, &ctx).await.is_ok());
    assert!(!default.exists(), "a list makes no folder");
    assert!(create(&state, &ctx).await.is_ok());
    assert_eq!(StudioDocuments::at(default).usage().unwrap().pictures, 1);
}
