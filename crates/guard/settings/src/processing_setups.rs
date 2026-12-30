//! Named processing setups: save, apply, import, and export the parameters of
//! the stack processing editors, shared across every configured database.
//!
//! Role enforcement is the standard middleware rule: GET is open to viewers,
//! and the mutating verbs land in `requires_write`, so only an editor (or an
//! open local server) can change setups. Settings are validated by
//! deserializing into the exact types the build endpoints consume, then stored
//! in that canonical form — a setup that saves is a setup the pipeline can
//! parse. Parameter ranges are still the build endpoints' business.
//!
//! The Color setup marked as the default supplies the pipeline every new
//! color preview starts from; [`default_color_processing`] is the one place
//! the server reads it, for a person's builds and automatic refreshes alike.

use axum::{
    extract::{Path, State},
    Json,
};
use psf_guard_core::host::require_registry_path;
use psf_guard_core::host::ServerSettings;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_stack_preview::color::StackColorProcessing;
use psf_guard_stack_preview::processing_setups::{
    canonical_settings, default_color_processing_in, load_registry,
};
use psf_guard_studio_pictures::processing_setups::{
    ProcessingSetupKind, ProcessingSetupRecord, ProcessingSetupsRegistry,
};

/// What the processing setup routes need beyond the server's settings.
pub trait SetupsHost: ServerSettings {
    /// Held while a route rewrites the processing setups file.
    fn setups_lock(&self) -> &std::sync::Mutex<()>;
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ProcessingSetupsDocument")]
pub struct ProcessingSetupsResponse {
    pub schema_version: u32,
    pub setups: Vec<ProcessingSetupRecord>,
    /// The Color setup new color previews start from. `None` when no setup
    /// is marked, and the built-in pipeline applies.
    pub default_color: Option<String>,
    /// The pipeline new color previews start from, with a stretch for every
    /// channel: the marked setup's, or the built-in one.
    pub default_color_processing: StackColorProcessing,
    /// The View setup a channel's first stack gets its processing from.
    /// Null when no View setup is marked, and new stacks show the automatic
    /// stretch.
    pub default_view: Option<String>,
}

impl ProcessingSetupsResponse {
    fn of(registry: ProcessingSetupsRegistry) -> Self {
        Self {
            schema_version: registry.schema_version,
            default_color: registry
                .default_color_setup()
                .map(|setup| setup.name.clone()),
            default_color_processing: default_color_processing_in(&registry),
            default_view: registry
                .default_view_setup()
                .map(|setup| setup.name.clone()),
            setups: registry.setups,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct SaveSetupRequest {
    pub name: String,
    pub kind: ProcessingSetupKind,
    pub settings: serde_json::Value,
}

#[derive(Debug, Deserialize)]
pub struct ImportSetupsRequest {
    /// The export format: the registry file itself.
    pub schema_version: u32,
    pub setups: Vec<ImportedSetup>,
}

#[derive(Debug, Deserialize)]
pub struct ImportedSetup {
    pub name: String,
    pub kind: ProcessingSetupKind,
    pub settings: serde_json::Value,
    // Imports are stamped fresh. The timestamps only tell the seeded
    // default setup, which has none until someone saves over it.
    #[serde(default)]
    pub created_unix_seconds: Option<i64>,
    #[serde(default)]
    pub updated_unix_seconds: Option<i64>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ProcessingSetupsImportResult")]
pub struct ImportSetupsResponse {
    pub imported: usize,
    pub replaced: usize,
    /// Seeded default setups nobody edited, left out because this install
    /// already has a setup of that name.
    pub skipped: usize,
    pub setups: Vec<ProcessingSetupRecord>,
}

fn setups_path<H: SetupsHost>(state: &H) -> Result<PathBuf, AppError> {
    let registry = require_registry_path(state)?;
    Ok(ProcessingSetupsRegistry::path_for_database_registry(
        &registry,
    ))
}

fn save_registry(
    registry: &ProcessingSetupsRegistry,
    path: &std::path::Path,
) -> Result<(), AppError> {
    registry
        .save(path)
        .map_err(|error| AppError::InternalError(error.to_string()))
}

/// GET /api/processing-setups — also the export document: saving this
/// response verbatim yields a file the import endpoint accepts.
pub async fn list_setups<H: SetupsHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<ProcessingSetupsResponse>>, AppError> {
    // A server without a persistent registry has nowhere to keep setups; an
    // empty list with the built-in color pipeline reads better in every
    // panel than an error banner.
    let registry = match setups_path(&*state) {
        Ok(path) => load_registry(&path)?,
        Err(_) => ProcessingSetupsRegistry::default(),
    };
    Ok(Json(ApiResponse::success(ProcessingSetupsResponse::of(
        registry,
    ))))
}

/// POST /api/processing-setups — create or replace one setup by name.
pub async fn save_setup<H: SetupsHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<SaveSetupRequest>,
) -> Result<Json<ApiResponse<ProcessingSetupRecord>>, AppError> {
    let path = setups_path(&*state)?;
    let settings = canonical_settings(request.kind, request.settings)?;
    let now = chrono::Utc::now().timestamp();
    let record = ProcessingSetupRecord {
        name: request.name,
        kind: request.kind,
        settings,
        created_unix_seconds: now,
        updated_unix_seconds: now,
        other_fields: Default::default(),
    };
    let saved_name = record.name.clone();

    let _guard = state.setups_lock().lock().unwrap();
    let mut registry = load_registry(&path)?;
    registry
        .upsert(record)
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    save_registry(&registry, &path)?;
    let saved = registry
        .find(&saved_name)
        .cloned()
        .ok_or_else(|| AppError::InternalError("Saved setup did not persist".into()))?;
    Ok(Json(ApiResponse::success(saved)))
}

/// DELETE /api/processing-setups/{name}
pub async fn delete_setup<H: SetupsHost>(
    State(state): State<Arc<H>>,
    Path(name): Path<String>,
) -> Result<Json<ApiResponse<ProcessingSetupsResponse>>, AppError> {
    let path = setups_path(&*state)?;
    let _guard = state.setups_lock().lock().unwrap();
    let mut registry = load_registry(&path)?;
    if !registry
        .remove(&name)
        .map_err(|error| AppError::Conflict(error.to_string()))?
    {
        return Err(AppError::NotFoundMessage(format!(
            "No processing setup is named {name}"
        )));
    }
    save_registry(&registry, &path)?;
    Ok(Json(ApiResponse::success(ProcessingSetupsResponse::of(
        registry,
    ))))
}

/// PUT /api/processing-setups/{name}/default — make a setup the default of
/// its kind: a Color setup for new color previews, a View setup for new
/// channel stacks. Both hold for a person's builds and automatic ones alike.
pub async fn mark_default_setup<H: SetupsHost>(
    State(state): State<Arc<H>>,
    Path(name): Path<String>,
) -> Result<Json<ApiResponse<ProcessingSetupsResponse>>, AppError> {
    let path = setups_path(&*state)?;
    let _guard = state.setups_lock().lock().unwrap();
    let mut registry = load_registry(&path)?;
    if registry.find(&name).is_none() {
        return Err(AppError::NotFoundMessage(format!(
            "No processing setup is named {name}"
        )));
    }
    registry
        .mark_default(&name)
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    save_registry(&registry, &path)?;
    Ok(Json(ApiResponse::success(ProcessingSetupsResponse::of(
        registry,
    ))))
}

/// DELETE /api/processing-setups/{name}/default — stop using a View setup
/// for new channel stacks.
pub async fn clear_default_setup<H: SetupsHost>(
    State(state): State<Arc<H>>,
    Path(name): Path<String>,
) -> Result<Json<ApiResponse<ProcessingSetupsResponse>>, AppError> {
    let path = setups_path(&*state)?;
    let _guard = state.setups_lock().lock().unwrap();
    let mut registry = load_registry(&path)?;
    if !registry
        .clear_default(&name)
        .map_err(|error| AppError::Conflict(error.to_string()))?
    {
        return Err(AppError::NotFoundMessage(format!(
            "No default processing setup is named {name}"
        )));
    }
    save_registry(&registry, &path)?;
    Ok(Json(ApiResponse::success(ProcessingSetupsResponse::of(
        registry,
    ))))
}

/// POST /api/processing-setups/import — merge an exported file into the
/// registry, replacing same-named setups. All-or-nothing: one setup that does
/// not validate fails the whole import, so a partial file never lands quietly.
pub async fn import_setups<H: SetupsHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<ImportSetupsRequest>,
) -> Result<Json<ApiResponse<ImportSetupsResponse>>, AppError> {
    if request.schema_version
        != psf_guard_studio_pictures::processing_setups::CURRENT_SCHEMA_VERSION
    {
        return Err(AppError::BadRequest(format!(
            "This import has schema {} but this server understands {}",
            request.schema_version,
            psf_guard_studio_pictures::processing_setups::CURRENT_SCHEMA_VERSION
        )));
    }
    let path = setups_path(&*state)?;
    let now = chrono::Utc::now().timestamp();

    let mut records = Vec::with_capacity(request.setups.len());
    for setup in request.setups {
        let untouched_seed =
            setup.created_unix_seconds == Some(0) && setup.updated_unix_seconds == Some(0);
        let settings =
            canonical_settings(setup.kind, setup.settings).map_err(|error| match error {
                AppError::BadRequest(message) => {
                    AppError::BadRequest(format!("Setup \"{}\": {message}", setup.name))
                }
                other => other,
            })?;
        let record = ProcessingSetupRecord {
            name: setup.name,
            kind: setup.kind,
            settings,
            created_unix_seconds: now,
            updated_unix_seconds: now,
            other_fields: Default::default(),
        };
        records.push((record, untouched_seed));
    }

    let _guard = state.setups_lock().lock().unwrap();
    let mut registry = load_registry(&path)?;
    let mut imported = 0usize;
    let mut replaced = 0usize;
    let mut skipped = 0usize;
    let mut staged = registry.clone();
    for (record, untouched_seed) in records {
        // Another install's built-in pipeline must not replace this one's
        // own setup of the same name, such as an edited "Default".
        if untouched_seed && staged.find(&record.name).is_some() {
            skipped += 1;
            continue;
        }
        if staged
            .upsert(record)
            .map_err(|error| AppError::BadRequest(error.to_string()))?
        {
            replaced += 1;
        } else {
            imported += 1;
        }
    }
    save_registry(&staged, &path)?;
    registry = staged;
    Ok(Json(ApiResponse::success(ImportSetupsResponse {
        imported,
        replaced,
        skipped,
        setups: registry.setups,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_guard_stack_preview::host::StackHost;
    use psf_guard_stack_preview::test_host::TestHost;

    impl SetupsHost for TestHost {
        fn setups_lock(&self) -> &std::sync::Mutex<()> {
            static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
            &LOCK
        }
    }
    use psf_guard_stack_preview::processing_setups::{
        builtin_color_processing, builtin_color_settings,
    };

    fn stretch(target_median: f64) -> serde_json::Value {
        serde_json::json!([{
            "model": { "type": "auto-mtf", "target_median": target_median, "shadows_clip": -2.8 },
            "color_strategy": "linked",
        }])
    }

    fn state_with_setups(directory: &std::path::Path) -> (Arc<TestHost>, PathBuf) {
        let state = Arc::new(TestHost::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        let registry = directory.join("config.json");
        state.registry.set_path(Some(registry.clone()));
        (
            state,
            ProcessingSetupsRegistry::path_for_database_registry(&registry),
        )
    }

    async fn listed(state: &Arc<TestHost>) -> ProcessingSetupsResponse {
        list_setups(State(Arc::clone(state)))
            .await
            .unwrap()
            .0
            .data
            .unwrap()
    }

    fn save_request(
        name: &str,
        kind: ProcessingSetupKind,
        settings: serde_json::Value,
    ) -> Json<SaveSetupRequest> {
        Json(SaveSetupRequest {
            name: name.into(),
            kind,
            settings,
        })
    }

    #[tokio::test]
    async fn the_list_shows_the_seeded_default_without_writing_it() {
        let directory = tempfile::tempdir().unwrap();
        let (state, path) = state_with_setups(directory.path());
        let listing = listed(&state).await;
        assert_eq!(listing.default_color.as_deref(), Some("Default"));
        assert_eq!(listing.setups.len(), 1);
        assert_eq!(listing.setups[0].settings, builtin_color_settings());
        assert_eq!(
            serde_json::to_value(&listing.default_color_processing).unwrap(),
            serde_json::to_value(builtin_color_processing()).unwrap()
        );
        assert!(!path.exists(), "a read wrote the setups file");
        // The automatic refresh reads the same pipeline.
        assert_eq!(
            serde_json::to_value(StackHost::default_color_processing(&*state)).unwrap(),
            serde_json::to_value(&listing.default_color_processing).unwrap()
        );

        // The next change writes the seed with it.
        let _ = save_setup(
            State(Arc::clone(&state)),
            save_request(
                "Bright",
                ProcessingSetupKind::View,
                serde_json::json!({"model": {"type": "identity"}}),
            ),
        )
        .await
        .unwrap();
        let stored = load_registry(&path).unwrap();
        assert_eq!(stored.default_color.as_deref(), Some("Default"));
        assert!(stored.find("Default").is_some());
    }

    #[tokio::test]
    async fn marking_a_setup_default_changes_what_new_color_previews_start_from() {
        let directory = tempfile::tempdir().unwrap();
        let (state, _) = state_with_setups(directory.path());
        let _ = save_setup(
            State(Arc::clone(&state)),
            save_request(
                "Faint",
                ProcessingSetupKind::Color,
                serde_json::json!({ "input_stretches": { "red": stretch(0.1), "green": stretch(0.1) } }),
            ),
        )
        .await
        .unwrap();
        let _ = save_setup(
            State(Arc::clone(&state)),
            save_request(
                "Bright",
                ProcessingSetupKind::View,
                serde_json::json!({"model": {"type": "identity"}}),
            ),
        )
        .await
        .unwrap();

        // A View setup is the default for new stacks, and leaves the Color
        // default alone.
        assert!(StackHost::default_view_setup(&*state).is_none());
        let marked = mark_default_setup(State(Arc::clone(&state)), Path("bright".into()))
            .await
            .unwrap()
            .0
            .data
            .unwrap();
        assert_eq!(marked.default_view.as_deref(), Some("Bright"));
        assert_eq!(marked.default_color.as_deref(), Some("Default"));
        assert_eq!(
            StackHost::default_view_setup(&*state).unwrap().name,
            "Bright"
        );
        let cleared = clear_default_setup(State(Arc::clone(&state)), Path("Bright".into()))
            .await
            .unwrap()
            .0
            .data
            .unwrap();
        assert_eq!(cleared.default_view, None);
        assert!(StackHost::default_view_setup(&*state).is_none());
        let again = clear_default_setup(State(Arc::clone(&state)), Path("Bright".into())).await;
        assert!(matches!(again, Err(AppError::NotFoundMessage(_))));
        let color = clear_default_setup(State(Arc::clone(&state)), Path("Default".into())).await;
        assert!(matches!(color, Err(AppError::Conflict(_))));

        let missing = mark_default_setup(State(Arc::clone(&state)), Path("Absent".into())).await;
        assert!(matches!(missing, Err(AppError::NotFoundMessage(_))));

        let listing = mark_default_setup(State(Arc::clone(&state)), Path("faint".into()))
            .await
            .unwrap()
            .0
            .data
            .unwrap();
        assert_eq!(listing.default_color.as_deref(), Some("Faint"));
        let automatic = StackHost::default_color_processing(&*state);
        assert_eq!(automatic.input_stretches.len(), 7);
        assert!(
            automatic.color_calibration.is_none(),
            "the setup's own, unset"
        );
        assert_eq!(
            serde_json::to_value(
                &automatic.input_stretches
                    [&psf_guard_stack_preview::color::StackColorRole::Luminance]
            )
            .unwrap(),
            stretch(0.1)
        );

        // The seed is an ordinary setup again once it is not the default.
        let _ = delete_setup(State(Arc::clone(&state)), Path("Default".into()))
            .await
            .unwrap();
        assert_eq!(
            listed(&state).await.setups.len(),
            2,
            "the seed does not come back"
        );
    }

    fn view_settings() -> serde_json::Value {
        serde_json::json!({"model": {"type": "identity"}})
    }

    #[tokio::test]
    async fn the_default_cannot_be_deleted_or_turned_into_a_view_setup() {
        let directory = tempfile::tempdir().unwrap();
        let (state, _) = state_with_setups(directory.path());
        let deleted = delete_setup(State(Arc::clone(&state)), Path("Default".into())).await;
        assert!(matches!(deleted, Err(AppError::Conflict(_))));

        // Saving a Color pipeline under its name edits it.
        let _ = save_setup(
            State(Arc::clone(&state)),
            save_request(
                "default",
                ProcessingSetupKind::Color,
                serde_json::json!({ "background_extraction": null, "output_stretches": [] }),
            ),
        )
        .await
        .unwrap();
        let listing = listed(&state).await;
        assert_eq!(listing.default_color.as_deref(), Some("Default"));
        assert!(listing
            .default_color_processing
            .background_extraction
            .is_none());
        let replaced = save_setup(
            State(Arc::clone(&state)),
            save_request("default", ProcessingSetupKind::View, view_settings()),
        )
        .await;
        assert!(matches!(replaced, Err(AppError::BadRequest(_))));
    }

    #[tokio::test]
    async fn a_view_setup_named_default_moves_the_seed_and_it_stays_the_default() {
        let directory = tempfile::tempdir().unwrap();
        let (state, path) = state_with_setups(directory.path());
        // An install with no setups file yet, as before 0.13.
        let _ = save_setup(
            State(Arc::clone(&state)),
            save_request("Default", ProcessingSetupKind::View, view_settings()),
        )
        .await
        .unwrap();
        let listing = listed(&state).await;
        assert_eq!(listing.default_color.as_deref(), Some("Default color"));
        assert_eq!(
            serde_json::to_value(&listing.default_color_processing).unwrap(),
            serde_json::to_value(builtin_color_processing()).unwrap()
        );
        let stored = ProcessingSetupsRegistry::load(&path).unwrap();
        assert_eq!(stored.default_color.as_deref(), Some("Default color"));

        // An older export with a view "Default" imports the same way.
        let directory = tempfile::tempdir().unwrap();
        let (state, _) = state_with_setups(directory.path());
        let _ = import_setups(
            State(Arc::clone(&state)),
            Json(
                serde_json::from_value(serde_json::json!({
                    "schema_version": 1,
                    "setups": [{ "name": "Default", "kind": "view", "settings": view_settings(),
                                 "created_unix_seconds": 5, "updated_unix_seconds": 5 }],
                }))
                .unwrap(),
            ),
        )
        .await
        .unwrap();
        let listing = listed(&state).await;
        assert_eq!(listing.default_color.as_deref(), Some("Default color"));
        assert_eq!(listing.setups.len(), 2);
    }

    async fn import(
        state: &Arc<TestHost>,
        setups: serde_json::Value,
    ) -> Result<Json<ApiResponse<ImportSetupsResponse>>, AppError> {
        import_setups(
            State(Arc::clone(state)),
            Json(
                serde_json::from_value(serde_json::json!({
                    "schema_version": 1,
                    "setups": setups,
                    // A list response saved as a file carries these.
                    "default_color": "Other",
                }))
                .unwrap(),
            ),
        )
        .await
    }

    #[tokio::test]
    async fn an_import_edits_the_default_by_name_and_keeps_the_mark() {
        let directory = tempfile::tempdir().unwrap();
        let (state, _) = state_with_setups(directory.path());
        let _ = import(
            &state,
            serde_json::json!([
                { "name": "Other", "kind": "color", "settings": { "output_stretches": [] } },
                { "name": "DEFAULT", "kind": "color", "settings": { "background_extraction": null } },
            ]),
        )
        .await
        .unwrap();
        let listing = listed(&state).await;
        assert_eq!(
            listing.default_color.as_deref(),
            Some("Default"),
            "an import does not move the mark"
        );
        assert!(listing
            .default_color_processing
            .background_extraction
            .is_none());

        // Once edited, an import cannot put a view setup in its place.
        let view_over_default = import(
            &state,
            serde_json::json!([{ "name": "Default", "kind": "view", "settings": view_settings() }]),
        )
        .await;
        assert!(matches!(view_over_default, Err(AppError::BadRequest(_))));
    }

    #[tokio::test]
    async fn another_installs_unedited_default_does_not_replace_this_ones() {
        let directory = tempfile::tempdir().unwrap();
        let (state, _) = state_with_setups(directory.path());
        let _ = save_setup(
            State(Arc::clone(&state)),
            save_request(
                "Default",
                ProcessingSetupKind::Color,
                serde_json::json!({ "background_extraction": null }),
            ),
        )
        .await
        .unwrap();
        // An export from an install whose seed nobody edited.
        let seed = serde_json::json!({
            "name": "Default", "kind": "color", "settings": builtin_color_settings(),
            "created_unix_seconds": 0, "updated_unix_seconds": 0,
        });
        let result = import(
            &state,
            serde_json::json!([seed, { "name": "Other", "kind": "color", "settings": {} }]),
        )
        .await
        .unwrap()
        .0
        .data
        .unwrap();
        assert_eq!(
            (result.imported, result.replaced, result.skipped),
            (1, 0, 1)
        );
        assert!(listed(&state)
            .await
            .default_color_processing
            .background_extraction
            .is_none());

        // An install without that name takes it, with fresh timestamps.
        let directory = tempfile::tempdir().unwrap();
        let (state, _) = state_with_setups(directory.path());
        let mut renamed = seed.clone();
        renamed["name"] = "Built in elsewhere".into();
        let result = import(&state, serde_json::json!([renamed]))
            .await
            .unwrap()
            .0
            .data
            .unwrap();
        assert_eq!((result.imported, result.skipped), (1, 0));
    }
}
