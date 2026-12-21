//! Handlers that list, add, change and remove the server's databases.

use super::*;
use psf_guard_core::host::require_registry_path;
use psf_guard_core::host::ServerSettings;
use psf_stacking::ids::DatabaseId;

/// List all configured databases. Used by the frontend to populate the DB
/// switcher and resolve the default `?db=` value.
pub async fn list_databases(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<Vec<DatabaseSummary>>>, AppError> {
    let mut summaries: Vec<DatabaseSummary> = state
        .all_databases()
        .iter()
        .map(|ctx| summary_of(&state, ctx))
        .collect();
    summaries.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(Json(ApiResponse::success(summaries)))
}

pub(super) fn summary_of(
    state: &AppState,
    ctx: &crate::databases::database_context::DatabaseContext,
) -> DatabaseSummary {
    DatabaseSummary {
        ts_sync: ctx.settings.ts_sync.clone(),
        id: ctx.id.clone(),
        name: ctx.name.clone(),
        database_path: ctx.database_path.clone(),
        image_directories: ctx.image_dirs.clone(),
        remote_image_upload: remote_image_upload_summary(ctx, &state.remote.sync_contacts),
        export_directory: ctx
            .settings
            .export_dir
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        process_directory: ctx
            .settings
            .process_dir
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        autoimport: ctx.settings.autoimport.clone(),
        scan_rules: (ctx.settings.scan_rules != Default::default())
            .then(|| ctx.settings.scan_rules.clone()),
    }
}

pub(super) fn remote_image_upload_summary(
    ctx: &crate::databases::database_context::DatabaseContext,
    contacts: &psf_guard_sync::sync_plugin::SyncContacts,
) -> RemoteImageUploadSummary {
    let config = ctx.settings.remote_image_upload.as_ref();
    let mut contacts = contacts.for_catalog(&ctx.id);
    let directory_layout = config.and_then(|config| config.directory_layout.as_ref());
    RemoteImageUploadSummary {
        // As saved: a folder that is missing now refuses uploads but does
        // not turn the setting off.
        enabled: config.is_some_and(|config| config.enabled),
        image_directory: config
            .map(|config| config.image_dir.clone())
            .filter(|directory| !directory.is_empty()),
        placement: config.map(|config| config.placement).unwrap_or_default(),
        directory_template: config
            .map(|config| config.fallback_directory_template().to_string())
            .unwrap_or_else(|| {
                psf_guard_core::db_registry::DEFAULT_REMOTE_UPLOAD_DIRECTORY_TEMPLATE.to_string()
            }),
        catalog_directory_template: directory_layout
            .filter(|layout| {
                layout.source
                    == psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Catalog
            })
            .map(|layout| layout.template.clone()),
        directory_template_source: directory_layout
            .map(|layout| layout.source)
            .unwrap_or_default(),
        directory_template_samples: directory_layout.map(|layout| layout.samples).unwrap_or(0),
        token_configured: config.is_some_and(|config| config.token_is_configured()),
        key_configured: config.is_some_and(|config| config.legacy_key_configured()),
        sync_enabled: config.is_some_and(|config| config.sync_enabled),
        peer_sync_enabled: config.is_some_and(|config| config.peer_sync_allowed()),
        clients: config
            .map(|config| {
                config
                    .clients
                    .iter()
                    .map(|client| RemoteClientSummary {
                        client_uuid: client.client_uuid.clone(),
                        name: client.name.clone(),
                        paired_at: client.paired_at,
                        kind: client.kind,
                        last_contact: contacts.remove(&client.client_uuid).map(Into::into),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        key_contact: config
            .filter(|config| config.legacy_key_configured())
            .and_then(|_| contacts.remove(psf_guard_core::db_registry::LEGACY_KEY_HOLDER))
            .map(Into::into),
    }
}

/// Refuse an image folder a save adds that does not exist, so a typed path
/// is checked. A folder the database already had may be missing (a drive
/// not mounted): the database still opens, and other settings still save.
pub(super) fn require_added_image_dirs_exist(
    dirs: &[String],
    previous: &[String],
) -> Result<(), AppError> {
    for dir in dirs.iter().filter(|dir| !previous.contains(dir)) {
        if !std::path::Path::new(dir).is_dir() {
            return Err(AppError::BadRequest(format!(
                "image directory does not exist: {dir}"
            )));
        }
    }
    Ok(())
}

/// Filesystem-safe stem for a managed database file, derived from the
/// user-facing name (`My Rig!` → `my-rig`).
fn sanitize_file_stem(name: &str) -> String {
    let mut stem: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while stem.contains("--") {
        stem = stem.replace("--", "-");
    }
    let stem = stem.trim_matches('-').to_string();
    if stem.is_empty() {
        "database".to_string()
    } else {
        stem
    }
}

/// First non-existing `<base>/<stem>[-N].sqlite`.
fn unique_db_file(base: &std::path::Path, stem: &str) -> std::path::PathBuf {
    let candidate = base.join(format!("{stem}.sqlite"));
    if !candidate.exists() {
        return candidate;
    }
    for n in 2.. {
        let candidate = base.join(format!("{stem}-{n}.sqlite"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod added_image_dir_tests {
    use super::require_added_image_dirs_exist;

    #[test]
    fn only_a_folder_the_save_adds_must_exist() {
        let tmp = tempfile::tempdir().unwrap();
        let present = tmp.path().to_string_lossy().into_owned();
        let moved = tmp.path().join("moved").to_string_lossy().into_owned();

        assert!(require_added_image_dirs_exist(std::slice::from_ref(&present), &[]).is_ok());
        assert!(require_added_image_dirs_exist(std::slice::from_ref(&moved), &[]).is_err());
        // Kept from before: the drive may be unplugged, and the rest saves.
        let kept = [moved, present.clone()];
        assert!(require_added_image_dirs_exist(&kept, &kept).is_ok());
        // Removing the missing one saves too.
        assert!(require_added_image_dirs_exist(&[present], &kept).is_ok());
    }
}

#[cfg(test)]
mod studio_folder_rename_tests {
    use super::*;

    /// A server with one database, `old`, that has a picture's file in its
    /// default PSF Studio folder. Returns the registry path too.
    fn server(folder: &std::path::Path) -> (Arc<AppState>, PathBuf) {
        let database = folder.join("old.sqlite");
        rusqlite::Connection::open(&database).unwrap();
        let images = folder.join("images");
        std::fs::create_dir_all(&images).unwrap();
        let registry = folder.join("config.json");
        std::fs::write(
            &registry,
            serde_json::json!({
                "schema_version": 2,
                "databases": [{
                    "id": "old", "name": "Old", "db_path": database, "image_dirs": [images]
                }]
            })
            .to_string(),
        )
        .unwrap();
        let state = Arc::new(
            AppState::from_databases(
                vec![],
                folder.join("cache").to_string_lossy().into_owned(),
                psf_guard_catalog::image_previews::PregenerationConfig::default(),
            )
            .unwrap(),
        );
        state.registry.set_path(Some(registry.clone()));
        state.access.set_database_management(true);
        let studio = psf_guard_studio_pictures::studio_home::default_folder(
            &registry,
            &DatabaseId::from("old"),
        )
        .unwrap();
        std::fs::create_dir_all(studio.join("files")).unwrap();
        std::fs::write(studio.join("files").join("a".repeat(64)), b"pixels").unwrap();
        (state, registry)
    }

    async fn rename(
        state: &Arc<AppState>,
        request: UpdateDatabaseRequest,
    ) -> Result<Json<ApiResponse<DatabaseSummary>>, AppError> {
        update_database_route(
            State(state.clone()),
            Path(DatabaseId::from("old")),
            Json(request),
        )
        .await
    }

    fn registry_entry(registry: &std::path::Path) -> psf_guard_core::db_registry::DbEntry {
        let registry = psf_guard_core::db_registry::DbRegistry::load_or_init(registry).unwrap();
        assert_eq!(registry.databases.len(), 1);
        registry.databases[0].clone()
    }

    #[tokio::test]
    async fn a_rename_that_fails_leaves_the_studio_folder_under_the_old_id() {
        let folder = tempfile::tempdir().unwrap();
        let (state, registry) = server(folder.path());
        let old = psf_guard_studio_pictures::studio_home::default_folder(
            &registry,
            &DatabaseId::from("old"),
        )
        .unwrap();
        let new = psf_guard_studio_pictures::studio_home::default_folder(
            &registry,
            &DatabaseId::from("new"),
        )
        .unwrap();
        // The new slug is fine, but the database file cannot be opened, so
        // the save fails after the request was checked.
        let failed = rename(
            &state,
            UpdateDatabaseRequest {
                slug: Some("new".into()),
                db_path: Some(folder.path().join("images").to_string_lossy().into_owned()),
                ..Default::default()
            },
        )
        .await;
        assert!(failed.is_err(), "a folder is not a database");
        assert_eq!(registry_entry(&registry).id, "old");
        assert!(
            old.join("files").join("a".repeat(64)).is_file(),
            "the pictures stay where the registry's id finds them"
        );
        assert!(!new.exists());
    }

    #[tokio::test]
    async fn a_rename_that_is_saved_takes_the_studio_folder_with_it() {
        let folder = tempfile::tempdir().unwrap();
        let (state, registry) = server(folder.path());
        let old = psf_guard_studio_pictures::studio_home::default_folder(
            &registry,
            &DatabaseId::from("old"),
        )
        .unwrap();
        let new = psf_guard_studio_pictures::studio_home::default_folder(
            &registry,
            &DatabaseId::from("new"),
        )
        .unwrap();
        let Json(renamed) = rename(
            &state,
            UpdateDatabaseRequest {
                slug: Some("new".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(renamed.data.unwrap().id, "new");
        let entry = registry_entry(&registry);
        assert_eq!((entry.id.as_str(), entry.studio_dir), ("new", None));
        assert!(new.join("files").join("a".repeat(64)).is_file());
        assert!(!old.exists());
        assert_eq!(
            state
                .get_database(&DatabaseId::from("new"))
                .unwrap()
                .studio_home
                .chosen(),
            None
        );
    }

    #[tokio::test]
    async fn a_studio_folder_that_cannot_follow_is_kept_as_the_chosen_one() {
        let folder = tempfile::tempdir().unwrap();
        let (state, registry) = server(folder.path());
        let old = psf_guard_studio_pictures::studio_home::default_folder(
            &registry,
            &DatabaseId::from("old"),
        )
        .unwrap();
        // A folder is already where the renamed one would go.
        let new = psf_guard_studio_pictures::studio_home::default_folder(
            &registry,
            &DatabaseId::from("new"),
        )
        .unwrap();
        std::fs::create_dir_all(&new).unwrap();
        let Json(renamed) = rename(
            &state,
            UpdateDatabaseRequest {
                slug: Some("new".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(renamed.data.unwrap().id, "new");
        let entry = registry_entry(&registry);
        assert_eq!(entry.id, "new");
        assert_eq!(
            entry.studio_dir.as_deref(),
            Some(old.to_string_lossy().as_ref())
        );
        assert!(old.join("files").join("a".repeat(64)).is_file());
        assert_eq!(
            state
                .get_database(&DatabaseId::from("new"))
                .unwrap()
                .studio_home
                .chosen(),
            Some(old)
        );
    }
}

/// `POST /api/databases` — register a new database. Validates that the file
/// opens, persists the registry, and inserts the new `DatabaseContext` into
/// the in-memory map.
pub async fn add_database_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AddDatabaseRequest>,
) -> Result<Json<ApiResponse<DatabaseSummary>>, AppError> {
    use crate::databases::database_context::DatabaseContext;
    use psf_guard_core::db_registry::DbRegistry;

    state.require_database_management()?;
    require_added_image_dirs_exist(&req.image_dirs, &[])?;
    let registry_path = require_registry_path(&state)?;
    let _registry_guard = state.registry.write.lock().await;
    let mut reg = DbRegistry::load_or_init(&registry_path)
        .map_err(|e| AppError::InternalError(format!("loading registry: {}", e)))?;

    let entry = reg
        .add(req.name, req.db_path, req.image_dirs, req.slug)
        .map_err(|e| AppError::BadRequest(e.to_string()))?
        .clone();

    // Open the connection now so persisting bad config can't outlive a failure.
    let ctx = Arc::new(
        DatabaseContext::from_entry(&entry, state.storage_roots.clone())
            .map_err(|e| AppError::BadRequest(format!("opening database: {}", e)))?,
    );

    reg.save(&registry_path)
        .map_err(|e| AppError::InternalError(format!("persisting registry: {}", e)))?;

    // Its query indexes and readout modes, as at start.
    state.add_database(ctx.clone());

    // Kick a background refresh for the newly-registered DB so file/dir caches
    // populate without the user having to refresh manually.
    let _ = psf_guard_catalog::refresh::ensure_cache_available(&*ctx);
    // Grade its calibration frames and judge its projects, as at start, and
    // measure the flats it has not measured.
    psf_guard_calibration::quality::request(&state, &ctx.key());
    psf_guard_calibration::flat_measure::queue(
        &state,
        &ctx.key(),
        psf_stacking::calibration::flat_groups::job::Scope::everything(),
    );

    Ok(Json(ApiResponse::success(summary_of(&state, &ctx))))
}

/// `PUT /api/databases/{db_id}` — update name / slug / db_path / image_dirs.
/// Reopens the connection if `db_path` or `image_dirs` change. Slug rename is
/// allowed; the cache directory move is queued for B5.
pub async fn update_database_route(
    State(state): State<Arc<AppState>>,
    Path(db_id): Path<DatabaseId>,
    Json(req): Json<UpdateDatabaseRequest>,
) -> Result<Json<ApiResponse<DatabaseSummary>>, AppError> {
    use psf_guard_core::db_registry::DbRegistry;

    state.require_database_management()?;
    let registry_path = require_registry_path(&state)?;
    let _registry_guard = state.registry.write.lock().await;
    let mut reg = DbRegistry::load_or_init(&registry_path)
        .map_err(|e| AppError::InternalError(format!("loading registry: {}", e)))?;

    let previous_entry = reg.find(&db_id).cloned().ok_or(AppError::NotFound)?;
    check_database_update(&state, &registry_path, &db_id, &previous_entry, &req)?;

    reg.update(
        &db_id,
        req.name.clone(),
        req.slug.clone(),
        req.db_path.clone(),
        req.image_dirs.clone(),
    )
    .map_err(|e| AppError::BadRequest(e.to_string()))?;

    // Pull the entry back out (post-rename) so we can rebuild the context.
    let new_id = req
        .slug
        .clone()
        .map(DatabaseId::from)
        .unwrap_or_else(|| db_id.clone());
    let layout_chosen = apply_connection_updates(&mut reg, &new_id, &previous_entry, &req)?;
    scan_remote_image_layout(&mut reg, &new_id, &previous_entry, &req, layout_chosen).await?;
    apply_folder_and_import_updates(&mut reg, &new_id, &req)?;
    let entry = registry_entry_mut(&mut reg, &new_id)?.clone();

    // If the slug changed, move the database's folders so previews, stacks
    // and masters carry over to the new identity. Failure is non-fatal:
    // worst case they are generated again under the new slug.
    let renamed = (new_id != db_id).then(|| {
        psf_guard_core::storage::relocate::rename_database(&state.storage_roots, &db_id, &new_id)
    });
    for failure in renamed.iter().flat_map(|renamed| &renamed.failures) {
        tracing::warn!("Renaming {db_id} to {new_id}: {failure}");
    }

    let new_ctx = Arc::new(
        crate::databases::database_context::DatabaseContext::from_entry(
            &entry,
            state.storage_roots.clone(),
        )
        .map_err(|e| AppError::BadRequest(format!("opening database: {}", e)))?,
    );
    if renamed.is_some_and(|renamed| renamed.calibration_moved) {
        let catalog = Arc::clone(&new_ctx);
        let from = state.storage_roots.calibration.join(&db_id);
        let _ = tokio::task::spawn_blocking(move || {
            psf_guard_core::storage::relocate::follow_master_rows(
                &catalog,
                &from,
                &catalog.calibration_root,
            )
        })
        .await;
    }

    reg.save(&registry_path)
        .map_err(|e| AppError::InternalError(format!("persisting registry: {}", e)))?;

    replace_database_context(
        &state,
        &mut reg,
        DatabaseRename {
            registry_path: &registry_path,
            previous_entry: &previous_entry,
            old_id: &db_id,
            new_id: &new_id,
        },
        &new_ctx,
    )?;

    let _ = psf_guard_catalog::refresh::ensure_cache_available(&*new_ctx);
    // Lights may be found elsewhere, or found at last.
    if previous_entry.image_dirs != entry.image_dirs {
        psf_guard_calibration::health::request(&state, &new_ctx.key());
    }

    Ok(Json(ApiResponse::success(summary_of(&state, &new_ctx))))
}

/// The registry entry with this id, after `DbRegistry::update` renamed it.
fn registry_entry_mut<'a>(
    reg: &'a mut psf_guard_core::db_registry::DbRegistry,
    id: &DatabaseId,
) -> Result<&'a mut psf_guard_core::db_registry::DbEntry, AppError> {
    reg.databases
        .iter_mut()
        .find(|entry| entry.id == *id)
        .ok_or(AppError::InternalError(
            "registry update lost the entry".into(),
        ))
}

/// Refuses a database update before anything changes: a new slug while
/// PSF Studio files cannot follow it, an added image folder that does not
/// exist, or a new path for an imported catalog.
fn check_database_update(
    state: &AppState,
    registry_path: &std::path::Path,
    db_id: &DatabaseId,
    previous_entry: &psf_guard_core::db_registry::DbEntry,
    req: &UpdateDatabaseRequest,
) -> Result<(), AppError> {
    if req.slug.as_ref().is_some_and(|slug| slug != db_id) {
        psf_guard_studio_pictures::folder_routes::refuse_rename(state, registry_path, db_id)?;
    }
    if let Some(image_dirs) = &req.image_dirs {
        require_added_image_dirs_exist(image_dirs, &previous_entry.image_dirs)?;
    }
    if previous_entry.ts_sync.is_some()
        && req
            .db_path
            .as_ref()
            .is_some_and(|path| path != &previous_entry.db_path)
    {
        return Err(AppError::BadRequest(
            "An imported catalog keeps its PSF Guard database path.".into(),
        ));
    }
    Ok(())
}

/// Applies the Target Scheduler sync and remote upload settings of a
/// database update. Returns whether the request chose a folder layout for
/// remote uploads, which a catalog scan in the same save must not override.
fn apply_connection_updates(
    reg: &mut psf_guard_core::db_registry::DbRegistry,
    new_id: &DatabaseId,
    previous_entry: &psf_guard_core::db_registry::DbEntry,
    req: &UpdateDatabaseRequest,
) -> Result<bool, AppError> {
    if let Some(settings) = req.ts_sync.as_ref() {
        if previous_entry
            .ts_sync
            .as_ref()
            .is_none_or(|previous| previous.source_path != settings.source_path)
        {
            return Err(AppError::BadRequest("Import a Target Scheduler file to create its sync connection. An existing connection cannot be changed to another source.".into()));
        }
        let entry = registry_entry_mut(reg, new_id)?;
        settings
            .validate(std::path::Path::new(&entry.db_path))
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        entry.ts_sync = Some(settings.clone());
    }
    match req.remote_image_upload.as_ref() {
        Some(update) => apply_remote_image_upload_update(registry_entry_mut(reg, new_id)?, update),
        None => Ok(false),
    }
}

/// Matches the remote upload folder layout to the catalog's folders when
/// the update changed what the layout depends on, or asked for a rescan.
async fn scan_remote_image_layout(
    reg: &mut psf_guard_core::db_registry::DbRegistry,
    new_id: &DatabaseId,
    previous_entry: &psf_guard_core::db_registry::DbEntry,
    req: &UpdateDatabaseRequest,
    layout_chosen: bool,
) -> Result<(), AppError> {
    let updated_entry = &*registry_entry_mut(reg, new_id)?;
    let rescan_requested = req
        .remote_image_upload
        .as_ref()
        .is_some_and(|update| update.rescan_directory_layout);
    let remote_layout_scan = updated_entry
        .remote_image_upload
        .as_ref()
        .filter(|config| {
            config.enabled
                && config.placement == psf_guard_core::db_registry::RemoteImageUploadPlacement::TargetTree
                // A scan whose result a layout chosen in this save would
                // discard is not run: it walks the receive root under the
                // registry write lock. An explicit rescan is run and wins.
                && (!layout_chosen || rescan_requested)
                && remote_image_layout_needs_scan(
                    previous_entry,
                    updated_entry,
                    req.remote_image_upload.as_ref(),
                )
        })
        .map(|config| {
            config
                .validated_image_dir(&updated_entry.image_dirs)
                .map(|receive_root| (updated_entry.db_path.clone(), receive_root))
                .map_err(|error| AppError::BadRequest(error.to_string()))
        })
        .transpose()?;
    let Some((database_path, receive_root)) = remote_layout_scan else {
        return Ok(());
    };
    let detected = tokio::task::spawn_blocking(move || {
        psf_guard_sync::remote_upload_layout::detect_catalog_directory_layout(
            &database_path,
            &receive_root,
        )
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("remote upload layout scan failed: {error}"))
    })?;
    let detected = match detected {
        Ok(detected) => detected,
        Err(error) => {
            tracing::warn!(
                database = %new_id,
                "Could not detect remote upload catalog layout; using preset: {error:#}"
            );
            None
        }
    };
    let config = registry_entry_mut(reg, new_id)?
        .remote_image_upload
        .as_mut()
        .expect("layout scanning requires remote upload configuration");
    adopt_detected_layout(config, detected, layout_chosen && !rescan_requested);
    Ok(())
}

/// An absolute folder from a settings field, or none when the field is
/// blank. `label` begins the error for a relative path.
fn absolute_folder_or_none(value: &str, label: &str) -> Result<Option<String>, AppError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if std::path::Path::new(trimmed).is_relative() {
        return Err(AppError::BadRequest(format!(
            "{label} must be an absolute path"
        )));
    }
    Ok(Some(trimmed.to_string()))
}

/// Applies the export and process folders, the automatic import settings
/// and the scan rules of a database update.
fn apply_folder_and_import_updates(
    reg: &mut psf_guard_core::db_registry::DbRegistry,
    new_id: &DatabaseId,
    req: &UpdateDatabaseRequest,
) -> Result<(), AppError> {
    if let Some(export_dir) = req.export_dir.as_ref() {
        registry_entry_mut(reg, new_id)?.export_dir =
            absolute_folder_or_none(export_dir, "Export directory")?;
    }
    if let Some(process_dir) = req.process_dir.as_ref() {
        registry_entry_mut(reg, new_id)?.process_dir =
            absolute_folder_or_none(process_dir, "Process directory")?;
    }
    if let Some(autoimport) = req.autoimport.as_ref() {
        autoimport
            .validate()
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        // Off with default choices reads as unset, so a registry that never
        // heard of the feature stays as it was.
        registry_entry_mut(reg, new_id)?.autoimport =
            if *autoimport == psf_guard_core::db_registry::AutoImportSettings::default() {
                None
            } else {
                Some(autoimport.clone())
            };
    }
    if let Some(scan_rules) = req.scan_rules.as_ref() {
        let scan_rules = scan_rules.normalized();
        let entry = registry_entry_mut(reg, new_id)?;
        let roots: Vec<PathBuf> = entry.image_dirs.iter().map(PathBuf::from).collect();
        scan_rules
            .validate(&roots)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        // Rules that change nothing are stored as none.
        entry.scan_rules = (scan_rules != Default::default()).then_some(scan_rules);
    }
    Ok(())
}

/// A database's id before and after an update, which are the same when the
/// update kept the slug.
struct DatabaseRename<'a> {
    registry_path: &'a std::path::Path,
    previous_entry: &'a psf_guard_core::db_registry::DbEntry,
    old_id: &'a DatabaseId,
    new_id: &'a DatabaseId,
}

/// Puts the updated database's context in place of the old one, after the
/// registry was saved, and moves the default PSF Studio folder to a new
/// slug.
fn replace_database_context(
    state: &Arc<AppState>,
    reg: &mut psf_guard_core::db_registry::DbRegistry,
    rename: DatabaseRename<'_>,
    new_ctx: &Arc<crate::databases::database_context::DatabaseContext>,
) -> Result<(), AppError> {
    let DatabaseRename {
        registry_path,
        previous_entry,
        old_id: db_id,
        new_id,
    } = rename;
    // Held while the folder and the database's id change, so a Studio
    // document request reads the folder under one id or the other.
    let _no_studio_request_under_way = state.studio.documents_write.lock().unwrap();
    // The default PSF Studio folder is named for the slug, so it
    // follows a new one. It is renamed only now, after the registry
    // was saved with the new slug: a save that failed earlier returned
    // above and left the folder under the slug the registry still has.
    // If the folder cannot follow, the registry keeps the old folder as
    // the chosen one: the pictures in it are not made again.
    if new_id != db_id
        && previous_entry.studio_dir.is_none()
        && let Some(failure) =
            psf_guard_studio_pictures::folder_routes::follow_rename(registry_path, db_id, new_id)
    {
        tracing::warn!("Renaming {db_id} to {new_id}: {failure}");
        let kept = psf_guard_studio_pictures::studio_home::default_folder(registry_path, db_id)
            .map_err(|error| AppError::InternalError(error.to_string()))?;
        // In the running server first, so it reads the old folder even
        // if the registry cannot be saved a second time.
        new_ctx.studio_home.set(Some(kept.clone()));
        registry_entry_mut(reg, new_id)?.studio_dir = Some(kept.to_string_lossy().into_owned());
        if let Err(error) = reg.save(registry_path) {
            tracing::error!(
                "Renaming {db_id} to {new_id}: the registry could not record that the PSF \
                 Studio files stayed in {}: {error}",
                kept.display()
            );
        }
    }

    // If slug changed, remove the old entry.
    if new_id != db_id {
        state.databases.write().unwrap().remove(db_id);
    }
    state.add_database(new_ctx.clone());
    Ok(())
}

/// Apply a management client's receiver settings. Returns whether the
/// request chose a folder layout, which a catalog scan in the same save must
/// not override.
pub(super) fn apply_remote_image_upload_update(
    entry: &mut psf_guard_core::db_registry::DbEntry,
    update: &RemoteImageUploadUpdate,
) -> Result<bool, AppError> {
    let mut config = entry.remote_image_upload.clone().unwrap_or_default();
    let was_receiving = config.enabled;
    let was_syncing = config.sync_enabled;
    let peers_were_syncing = config.peer_sync_allowed();
    let previous_dir = config.image_dir.clone();
    config.enabled = update.enabled;
    if let Some(directory) = update.image_directory.as_ref() {
        config.image_dir = directory.trim().to_string();
    }
    if let Some(token) = update.token.as_ref() {
        config
            .set_token(token)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
    } else if update.clear_token {
        config.clear_token();
    }
    // Each grant changes alone: the peers' grant stops following the
    // plugins' the first time either is set.
    if update.sync_enabled.is_some() || update.peer_sync_enabled.is_some() {
        config.pin_peer_sync();
    }
    if let Some(sync_enabled) = update.sync_enabled {
        config.sync_enabled = sync_enabled;
    }
    if let Some(peer_sync_enabled) = update.peer_sync_enabled {
        let has_peer_credential = config.legacy_key_configured()
            || config.has_client_of(psf_guard_core::db_registry::RemoteClientKind::Peer);
        // Checked when the grant turns on. A save that leaves it on, such
        // as one that removes the key, is not refused.
        if peer_sync_enabled && !peers_were_syncing && !has_peer_credential {
            return Err(AppError::BadRequest(
                "pair a PSF Guard server or set a remote API key before turning on its sync".into(),
            ));
        }
        config.peer_sync_enabled = Some(peer_sync_enabled);
    }
    let target_tree_was_selected = update.placement.is_some_and(|placement| {
        placement == psf_guard_core::db_registry::RemoteImageUploadPlacement::TargetTree
            && config.placement
                != psf_guard_core::db_registry::RemoteImageUploadPlacement::TargetTree
    });
    if let Some(placement) = update.placement {
        config.placement = placement;
    }
    let mut layout_chosen = false;
    if let Some(template) = update
        .directory_template
        .as_deref()
        // In catalog mode a template, if a client sends one anyway, is not
        // used for anything, so it is neither validated nor stored.
        .filter(|_| {
            update.directory_template_source
                != Some(psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Catalog)
        })
    {
        use psf_guard_core::db_registry::{
            RemoteImageUploadDirectoryLayout, RemoteImageUploadTemplateSource,
        };
        psf_guard_core::remote_upload_template::validate_directory_template(template)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let template = template.trim().replace('\\', "/");
        // Is this template a choice, and does it hold against a catalog scan
        // in the same save?
        //
        // A client that says `preset` chose it — when it changes what is in
        // force. The form echoes the summary's template on every save, and
        // an echo must not turn a legacy entry with no layout into an
        // explicit one (that moves where calibration frames land). A real
        // choice holds against a scan even on the save that first switches
        // to the catalog tree: the form only says `preset` for a layout the
        // person touched.
        //
        // A client that says nothing is older than the field: as before
        // 0.9.3 a template counts when it differs from the stored fallback
        // (or the tree was just selected), and on that first-tree save the
        // first detection still decides, because such a client cannot tell
        // an untouched default from a pick.
        let (chosen, holds) = match update.directory_template_source {
            Some(RemoteImageUploadTemplateSource::Preset) => {
                let changes = template != config.directory_template()
                    || config.directory_layout.is_none() && target_tree_was_selected
                    || config.directory_layout.as_ref().is_some_and(|layout| {
                        layout.source == RemoteImageUploadTemplateSource::Catalog
                    });
                (changes, true)
            }
            Some(RemoteImageUploadTemplateSource::Catalog) => (false, false),
            None => (
                target_tree_was_selected || template != config.fallback_directory_template(),
                !target_tree_was_selected,
            ),
        };
        if chosen {
            // The chosen layout is the layout: it replaces a catalog match
            // rather than hiding behind it as the fallback (#399).
            config.directory_layout = Some(RemoteImageUploadDirectoryLayout {
                template: template.clone(),
                fallback_template: template,
                source: RemoteImageUploadTemplateSource::Preset,
                samples: 0,
            });
            layout_chosen = holds;
        }
    }
    // Checked when the grant turns on. Every save from Settings sends the
    // stored value back, so a save that removes the last credential, the
    // key, must not be refused for a grant that was already on.
    if config.sync_enabled && !was_syncing && !config.token_is_configured() {
        return Err(AppError::BadRequest(
            "generate a remote API key before enabling remote scheduler sync".into(),
        ));
    }
    // The receive folder is checked when uploads turn on or the folder
    // changes. A folder missing now refuses uploads but leaves the setting
    // on, so other changes (sync off, a new key) still save meanwhile.
    if config.enabled && (!was_receiving || config.image_dir != previous_dir) {
        config
            .validated_image_dir(&entry.image_dirs)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
    }
    entry.remote_image_upload = Some(config);
    Ok(layout_chosen)
}

/// Fold a catalog scan's result into the receiver settings. A layout chosen
/// in the same request wins over whatever the scan found: the person asked
/// for that layout, and a scan that promoted the catalog match back over it
/// is exactly what #399 reported. An empty or failed scan returns a catalog
/// layout to its fallback and leaves a chosen one alone.
pub(super) fn adopt_detected_layout(
    config: &mut psf_guard_core::db_registry::RemoteImageUploadConfig,
    detected: Option<psf_guard_sync::remote_upload_layout::DetectedDirectoryLayout>,
    layout_chosen: bool,
) {
    // The caller passes `layout_chosen = false` for an explicit rescan: the
    // person asked to match the catalog again, and that is the later wish.
    if layout_chosen {
        return;
    }
    match detected {
        Some(detected) => {
            config.directory_layout = Some(
                psf_guard_core::db_registry::RemoteImageUploadDirectoryLayout {
                    template: detected.template,
                    fallback_template: config.fallback_directory_template().to_string(),
                    source: psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Catalog,
                    samples: detected.samples,
                },
            );
        }
        None => reset_catalog_directory_layout(config),
    }
}

pub(super) fn remote_image_layout_needs_scan(
    previous: &psf_guard_core::db_registry::DbEntry,
    updated: &psf_guard_core::db_registry::DbEntry,
    request: Option<&RemoteImageUploadUpdate>,
) -> bool {
    if request.is_some_and(|request| request.rescan_directory_layout) {
        return true;
    }
    // A changed layout choice is deliberately not a trigger: choosing a
    // layout is a decision, not a reason to go looking for another. (It used
    // to be, and the scan promoted the catalog match back over the layout
    // just chosen — #399.)
    let previous_config = previous.remote_image_upload.as_ref();
    let updated_config = updated.remote_image_upload.as_ref();
    previous.db_path != updated.db_path
        || previous.image_dirs != updated.image_dirs
        || previous_config.map(|config| config.enabled)
            != updated_config.map(|config| config.enabled)
        || previous_config.map(|config| config.image_dir.trim())
            != updated_config.map(|config| config.image_dir.trim())
        || previous_config.map(|config| config.placement)
            != updated_config.map(|config| config.placement)
}

pub(super) fn reset_catalog_directory_layout(
    config: &mut psf_guard_core::db_registry::RemoteImageUploadConfig,
) {
    if config.directory_layout.as_ref().is_some_and(|layout| {
        layout.source == psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Catalog
    }) {
        let fallback = config.fallback_directory_template().to_string();
        config.directory_layout = Some(
            psf_guard_core::db_registry::RemoteImageUploadDirectoryLayout {
                template: fallback.clone(),
                fallback_template: fallback,
                source: psf_guard_core::db_registry::RemoteImageUploadTemplateSource::Preset,
                samples: 0,
            },
        );
    }
}

/// `DELETE /api/databases/{db_id}` — drop the registered database and delete
/// its rig's records, which cannot be undone. The file and its images stay on
/// disk. Open work refuses it with 409 and changes nothing. Returns 200 with
/// `{removed: true}` even on first-call (idempotent on the surface).
pub async fn remove_database_route(
    State(state): State<Arc<AppState>>,
    Path(db_id): Path<DatabaseId>,
) -> Result<Json<ApiResponse<serde_json::Value>>, AppError> {
    use psf_guard_core::db_registry::DbRegistry;
    use psf_guard_director::rig_removal::RemovalError;

    state.require_database_management()?;
    let registry_path = require_registry_path(&state)?;
    let _registry_guard = state.registry.write.lock().await;
    // Open work stops the removal while the database is still registered.
    let catalog = state.get_database(&db_id);
    if let Some(catalog) = &catalog
        && let Some(reason) = psf_guard_director::rig_removal::refusal(&state, catalog).await
    {
        return Err(AppError::Conflict(reason));
    }
    let mut reg = DbRegistry::load_or_init(&registry_path)
        .map_err(|e| AppError::InternalError(format!("loading registry: {}", e)))?;
    let removed_from_registry = reg
        .remove(&db_id)
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    reg.save(&registry_path)
        .map_err(|e| AppError::InternalError(format!("persisting registry: {}", e)))?;

    let removed_from_state = state.databases.write().unwrap().remove(&db_id).is_some();

    // The rig last, once the database is gone, so a registry failure above
    // leaves both in place. A rig that cannot be deleted now keeps its
    // records, and the database is removed all the same.
    let rig_removed = match catalog {
        Some(catalog) => match psf_guard_director::rig_removal::remove(&state, catalog).await {
            Ok(removed) => removed,
            Err(RemovalError::Refused(reason) | RemovalError::Failed(reason)) => {
                tracing::warn!(database = %db_id, %reason, "Removed a database but kept its rig's records");
                false
            }
        },
        None => false,
    };

    Ok(Json(ApiResponse::success(serde_json::json!({
        "removed": removed_from_registry || removed_from_state,
        "rig_removed": rig_removed,
    }))))
}

/// `POST /api/databases/create` — bootstrap a brand-new Target Scheduler
/// database (vendored schema), register it, and start a background import of
/// the given image directories. Gated like the other management routes.
pub async fn create_database_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateDatabaseRequest>,
) -> Result<Json<ApiResponse<CreateDatabaseResponse>>, AppError> {
    use psf_guard_core::db_registry::DbRegistry;

    state.require_database_management()?;
    let registry_path = require_registry_path(&state)?;

    if req.image_dirs.is_empty() {
        return Err(AppError::BadRequest(
            "image_dirs must contain at least one directory".into(),
        ));
    }
    for dir in &req.image_dirs {
        if !std::path::Path::new(dir).is_dir() {
            return Err(AppError::BadRequest(format!(
                "image directory does not exist: {}",
                dir
            )));
        }
    }

    // Reject invalid rules before creating a database or changing its registry.
    if let Some(rules) = &req.scan_rules {
        let roots: Vec<PathBuf> = req.image_dirs.iter().map(PathBuf::from).collect();
        rules
            .validate(&roots)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
    }
    let scan_rules = req.scan_rules.as_ref().map(|rules| rules.normalized());

    let _registry_guard = state.registry.write.lock().await;
    let mut reg = DbRegistry::load_or_init(&registry_path)
        .map_err(|e| AppError::InternalError(format!("loading registry: {}", e)))?;

    // Resolve where the new .sqlite lives: explicit path, or a managed file
    // under the registry's directory named after the database.
    let db_path = match &req.db_path {
        Some(p) => std::path::PathBuf::from(p),
        None => {
            let base = registry_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("databases");
            let stem = sanitize_file_stem(req.slug.as_deref().unwrap_or(&req.name));
            unique_db_file(&base, &stem)
        }
    };

    // Bootstrap on a blocking thread (fast, but it is filesystem + SQL work).
    let bootstrap_path = db_path.clone();
    tokio::task::spawn_blocking(move || psf_stacking::ts_schema::create_fresh_db(&bootstrap_path))
        .await
        .map_err(|e| AppError::InternalError(format!("bootstrap task failed: {}", e)))?
        .map_err(|e| AppError::BadRequest(format!("creating database: {}", e)))?;

    let id = reg
        .add(
            req.name.clone(),
            db_path.to_string_lossy().into_owned(),
            req.image_dirs.clone(),
            req.slug.clone(),
        )
        .map_err(|e| AppError::BadRequest(e.to_string()))?
        .id
        .clone();
    let entry = reg
        .databases
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or_else(|| AppError::InternalError("registry update lost the new database".into()))?;
    entry.scan_rules = scan_rules.filter(|rules| *rules != Default::default());
    let entry = entry.clone();

    let ctx = Arc::new(
        DatabaseContext::from_entry(&entry, state.storage_roots.clone())
            .map_err(|e| AppError::InternalError(format!("opening new database: {}", e)))?,
    );

    reg.save(&registry_path)
        .map_err(|e| AppError::InternalError(format!("persisting registry: {}", e)))?;

    state.add_database(ctx.clone());

    let options = psf_guard_import::commands::import::ImportOptions {
        time_gap_days: req
            .time_gap_days
            .unwrap_or(psf_guard_import::commands::import::grouping::DEFAULT_TIME_GAP_DAYS),
        profile_id: req.profile_id.clone(),
        dry_run: false,
        ..Default::default()
    };
    spawn_import_job(
        &state,
        ctx.clone(),
        req.image_dirs.clone(),
        options,
        req.backfill.unwrap_or(false),
        req.fill_metadata.unwrap_or(true),
    );

    Ok(Json(ApiResponse::success(CreateDatabaseResponse {
        database: summary_of(&state, &ctx),
        import: psf_guard_catalog::import_job::progress_snapshot(&ctx.jobs.import_job),
    })))
}
