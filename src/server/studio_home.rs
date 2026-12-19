//! `/api/db/{db}/studio-home`: the folder that holds a database's PSF
//! Studio files, and the job that moves them when Settings chooses another.
//! See `crate::studio_home` for the folder, the move and its journal.
//!
//! The move is a tracked job with one runner thread per database and a row
//! in the job line. While it copies, the old folder stays in use and whole:
//! Studio reads from it, and a save is answered 503 so no file is written
//! to the old folder after the copy passed it. When every file is copied
//! the job switches the database to the new folder, in the registry and in
//! memory, while it holds the lock every Studio document request takes. A
//! request therefore reads one whole folder or the other, never part of
//! each.
//!
//! Choosing a folder and moving files are behind the database-management
//! gate. Reading the folder in use is not.

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};

use crate::auth_registry::unix_now;
use crate::config::StorageRoots;
use crate::db_registry::DbRegistry;
use crate::server::extract::DbContext;
use crate::server::handlers::{require_database_management_allowed, require_registry_path};
use crate::server::state::AppState;
use crate::server::storage::relocate::{normalized, overlaps, same_folder};
use crate::studio_documents::{StudioDocuments, Usage};
use crate::studio_home::{self, Copied, CopyProgress, Journal, MovePreview};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;

/// The folder Settings chose for a database's Studio files, shared by
/// every clone of the database's context. `None` is the default folder
/// beside the registry.
#[derive(Clone, Debug, Default)]
pub struct StudioHome(Arc<RwLock<Option<PathBuf>>>);

impl StudioHome {
    pub fn chosen(&self) -> Option<PathBuf> {
        self.0.read().unwrap().clone()
    }

    pub fn set(&self, folder: Option<PathBuf>) {
        *self.0.write().unwrap() = folder;
    }
}

/// What a running move is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioHomeMoveStage")]
#[serde(rename_all = "snake_case")]
pub enum MoveStage {
    Copying,
    /// The database uses the new folder; the old copies are being removed.
    RemovingOld,
}

/// A move while it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct RunningMove {
    pub from: PathBuf,
    pub to: PathBuf,
    pub stage: MoveStage,
    pub progress: CopyProgress,
    pub stop_requested: bool,
}

#[derive(Default)]
struct MoveState {
    running: Option<RunningMove>,
    /// Whether an undo of the stopped move is removing files now. No move
    /// starts meanwhile.
    undoing: bool,
    /// How the last move ended, for Settings to show until the next one.
    last_note: Option<String>,
    last_error: Option<String>,
}

/// The moves of Studio files under way, by database id.
#[derive(Default)]
pub struct StudioHomeMoves(Mutex<HashMap<String, MoveState>>);

impl StudioHomeMoves {
    fn with<T>(&self, database: &str, change: impl FnOnce(&mut MoveState) -> T) -> T {
        let mut moves = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        change(moves.entry(database.to_string()).or_default())
    }

    /// Whether a move of the database's files runs now.
    pub fn is_running(&self, database: &str) -> bool {
        self.with(database, |state| state.running.is_some())
    }

    /// Marks a move as running. `false` when one already runs, or when an
    /// undo is removing a stopped move's files.
    pub fn begin(&self, database: &str, from: &FsPath, to: &FsPath, stage: MoveStage) -> bool {
        self.with(database, |state| {
            if state.running.is_some() || state.undoing {
                return false;
            }
            state.running = Some(RunningMove {
                from: from.to_path_buf(),
                to: to.to_path_buf(),
                stage,
                progress: CopyProgress::default(),
                stop_requested: false,
            });
            state.last_note = None;
            state.last_error = None;
            true
        })
    }

    /// Marks an undo of the database's stopped move as under way, until
    /// the returned value is dropped. `None` when a move runs or another
    /// undo is under way.
    ///
    /// A move and an undo take the same place, so Finish cannot copy files
    /// to the new folder while Undo removes them. An undo is not a
    /// `RunningMove`: it has no row in the job line, and it does not hold
    /// up saves, because it changes only the folder that is not in use.
    fn begin_undo(&self, database: &str) -> Option<Undoing<'_>> {
        self.with(database, |state| {
            if state.running.is_some() || state.undoing {
                return false;
            }
            state.undoing = true;
            true
        })
        .then(|| Undoing {
            moves: self,
            database: database.to_string(),
        })
    }

    fn update(&self, database: &str, change: impl FnOnce(&mut RunningMove)) {
        self.with(database, |state| {
            if let Some(running) = state.running.as_mut() {
                change(running);
            }
        });
    }

    fn stop_requested(&self, database: &str) -> bool {
        self.with(database, |state| {
            state
                .running
                .as_ref()
                .is_some_and(|running| running.stop_requested)
        })
    }

    fn end(&self, database: &str, outcome: Result<String, String>) {
        self.with(database, |state| {
            state.running = None;
            match outcome {
                Ok(note) => state.last_note = Some(note),
                Err(error) => state.last_error = Some(error),
            }
        });
    }

    fn running_move(&self, database: &str) -> Option<RunningMove> {
        self.with(database, |state| state.running.clone())
    }

    fn last(&self, database: &str) -> (Option<String>, Option<String>) {
        self.with(database, |state| {
            (state.last_note.clone(), state.last_error.clone())
        })
    }

    /// Every running move, for the job line.
    pub fn running(&self) -> Vec<(String, RunningMove)> {
        let moves = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut running: Vec<(String, RunningMove)> = moves
            .iter()
            .filter_map(|(database, state)| Some((database.clone(), state.running.clone()?)))
            .collect();
        running.sort_by(|left, right| left.0.cmp(&right.0));
        running
    }
}

/// An undo under way. Dropping it lets the next move or undo begin.
struct Undoing<'a> {
    moves: &'a StudioHomeMoves,
    database: String,
}

impl Drop for Undoing<'_> {
    fn drop(&mut self) {
        self.moves
            .with(&self.database, |state| state.undoing = false);
    }
}

/// The folder a database's Studio files are in.
pub fn folder_in_use(
    state: &AppState,
    database: &str,
    home: &StudioHome,
) -> Result<PathBuf, AppError> {
    let registry = require_registry_path(state)?;
    studio_home::folder_in_use(&registry, database, home.chosen().as_deref())
        .map_err(|error| AppError::BadRequest(error.to_string()))
}

/// Why a database's Studio folder cannot be used now, when it cannot: the
/// folder is one a person chose and it is not there, as when its drive is
/// not connected. The message shows the folder and what to do.
///
/// Only the default folder is created when it is missing. Creating a
/// chosen folder would show a database with no pictures and save new ones
/// below the place the drive mounts at, on another drive.
pub fn unavailable_folder(home: &StudioHome) -> Option<String> {
    let folder = home.chosen()?;
    if folder.is_dir() {
        return None;
    }
    Some(format!(
        "This database's PSF Studio folder, {}, was not found, so nothing was read or saved. \
         If the folder is on an external or network drive, connect the drive and try again.",
        folder.display()
    ))
}

/// The folder a database's Studio files are in, once the server checked
/// that store work can use it. A chosen folder that is not there is
/// answered 503 with the message of `unavailable_folder`.
pub fn usable_folder(
    state: &AppState,
    database: &str,
    home: &StudioHome,
) -> Result<PathBuf, AppError> {
    match unavailable_folder(home) {
        Some(message) => Err(AppError::Busy(message)),
        None => folder_in_use(state, database, home),
    }
}

/// The refusal a save gets while the database's files are being moved.
pub fn refuse_write_during_move(state: &AppState, database: &str) -> Result<(), AppError> {
    match state.studio.home_moves.running_move(database) {
        Some(running) => Err(AppError::Busy(format!(
            "This database's PSF Studio files are being moved to {}. Nothing was saved: save \
             again when the move finishes.",
            running.to.display()
        ))),
        None => Ok(()),
    }
}

/// A move as Settings shows it.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioHomeMove")]
pub struct MoveView {
    /// `running`, `stopped` when a move stopped before the database was
    /// switched, or `switched` when the database uses the new folder and
    /// old copies remain to remove.
    #[ts(type = "'running' | 'stopped' | 'switched'")]
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stage: Option<MoveStage>,
    pub from: String,
    pub to: String,
    pub done_files: usize,
    pub total_files: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub stop_requested: bool,
    /// Whether the move can be undone: only before the switch.
    pub can_undo: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioHome")]
pub struct StudioHomeResponse {
    /// The folder in use.
    pub folder: String,
    /// Where the files are when no folder is chosen.
    pub default_folder: String,
    pub is_default: bool,
    pub usage: Usage,
    /// Why the folder could not be read, when it could not.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub folder_error: Option<String>,
    /// Whether this server lets a person choose another folder.
    pub can_change: bool,
    #[serde(rename = "move", skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub moving: Option<MoveView>,
    /// How the last move ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_error: Option<String>,
}

fn load_journal(registry: &FsPath, database: &str) -> Result<Option<Journal>, AppError> {
    let path = studio_home::journal_path(registry, database)
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    Journal::load(&path).map_err(|error| AppError::InternalError(error.to_string()))
}

fn response(
    state: &AppState,
    database: &str,
    home: &StudioHome,
) -> Result<StudioHomeResponse, AppError> {
    let registry = require_registry_path(state)?;
    let folder = folder_in_use(state, database, home)?;
    let default_folder = studio_home::default_folder(&registry, database)
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    let (usage, folder_error) = match unavailable_folder(home) {
        Some(message) => (Usage::default(), Some(message)),
        None => match StudioDocuments::at(folder.clone()).usage() {
            Ok(usage) => (usage, None),
            Err(error) => (Usage::default(), Some(format!("{error:#}"))),
        },
    };
    let moving = match state.studio.home_moves.running_move(database) {
        Some(running) => Some(MoveView {
            state: "running",
            stage: Some(running.stage),
            from: running.from.display().to_string(),
            to: running.to.display().to_string(),
            done_files: running.progress.done_files,
            total_files: running.progress.total_files,
            done_bytes: running.progress.done_bytes,
            total_bytes: running.progress.total_bytes,
            stop_requested: running.stop_requested,
            can_undo: false,
        }),
        None => load_journal(&registry, database)?.map(|journal| {
            let switched = same_folder(&journal.to, &folder);
            MoveView {
                state: if switched { "switched" } else { "stopped" },
                stage: None,
                from: journal.from.display().to_string(),
                to: journal.to.display().to_string(),
                done_files: journal.copied_files(),
                total_files: 0,
                done_bytes: 0,
                total_bytes: 0,
                stop_requested: false,
                can_undo: !switched,
            }
        }),
    };
    let (last_note, last_error) = state.studio.home_moves.last(database);
    Ok(StudioHomeResponse {
        is_default: same_folder(&folder, &default_folder),
        folder: folder.display().to_string(),
        default_folder: default_folder.display().to_string(),
        usage,
        folder_error,
        can_change: state.access.database_management_allowed(),
        moving,
        last_note,
        last_error,
    })
}

async fn respond(
    state: &Arc<AppState>,
    ctx: &DbContext,
) -> Result<Json<ApiResponse<StudioHomeResponse>>, AppError> {
    let (state, database, home) = (Arc::clone(state), ctx.id.clone(), ctx.studio_home.clone());
    let response = tokio::task::spawn_blocking(move || response(&state, &database, &home))
        .await
        .map_err(|error| {
            AppError::InternalError(format!("reading the folder failed: {error}"))
        })??;
    Ok(Json(ApiResponse::success(response)))
}

/// `GET /studio-home`: the folder in use, what it holds, and a move under
/// way or stopped.
pub async fn get_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
) -> Result<Json<ApiResponse<StudioHomeResponse>>, AppError> {
    respond(&state, &ctx).await
}

/// The body that names a folder. Blank is the default folder.
#[derive(Debug, Deserialize)]
pub struct FolderRequest {
    #[serde(default)]
    pub folder: String,
}

/// A folder a move may go to.
struct Target {
    /// The folder, absolute.
    folder: PathBuf,
    /// What the registry keeps for it: nothing for the default folder.
    chosen: Option<PathBuf>,
}

/// Works out the folder a request names and refuses one that cannot be a
/// database's Studio folder: a relative path, a folder inside the folder
/// in use or around it, another database's Studio folder, a folder that
/// holds a database's images, or one of the server's own storage folders.
/// Each refusal shows the folder it overlaps.
///
/// The default folder is not checked against image and storage folders: it
/// is where the files are unless a person chooses otherwise, so a move
/// back to it is always allowed.
fn target(
    registry_path: &FsPath,
    roots: &StorageRoots,
    database: &str,
    current: &FsPath,
    requested: &str,
) -> Result<Target, AppError> {
    let default_folder = studio_home::default_folder(registry_path, database)
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    let requested = requested.trim();
    let folder = if requested.is_empty() {
        default_folder.clone()
    } else {
        let folder = PathBuf::from(requested);
        if folder.is_relative() {
            return Err(AppError::BadRequest(format!(
                "The folder {requested} cannot hold PSF Studio files: it is not an absolute path"
            )));
        }
        normalized(&folder)
    };
    let refuse = |why: String| {
        Err(AppError::BadRequest(format!(
            "The folder {} cannot hold PSF Studio files: {why}",
            folder.display()
        )))
    };
    if !same_folder(&folder, current) && overlaps(&folder, current) {
        return refuse(format!(
            "it is inside the folder in use ({}), or holds it",
            current.display()
        ));
    }
    let registry = DbRegistry::load_or_init(registry_path)
        .map_err(|error| AppError::InternalError(format!("loading registry: {error}")))?;
    for other in registry
        .databases
        .iter()
        .filter(|entry| entry.id != database)
    {
        let Ok(theirs) = studio_home::folder_in_use(
            registry_path,
            &other.id,
            other.studio_dir.as_deref().map(FsPath::new),
        ) else {
            continue;
        };
        if overlaps(&folder, &theirs) {
            return refuse(format!(
                "the database {} keeps its PSF Studio files in {}",
                other.name,
                theirs.display()
            ));
        }
    }
    let chosen = (!same_folder(&folder, &default_folder)).then(|| folder.clone());
    if chosen.is_some() {
        for entry in &registry.databases {
            for images in entry
                .image_dirs
                .iter()
                .filter(|images| !images.trim().is_empty())
            {
                if overlaps(&folder, FsPath::new(images)) {
                    return refuse(format!(
                        "it is inside {images}, an image folder of the database {}, or holds \
                         it. Choose a folder that holds no image folder and is in none.",
                        entry.name
                    ));
                }
            }
        }
        for (root, holds) in [
            (&roots.cache, "its cache"),
            (&roots.stacks, "its stacks"),
            (&roots.calibration, "its calibration masters"),
        ] {
            if overlaps(&folder, root) {
                return refuse(format!(
                    "it is inside {}, where the server keeps {holds}, or holds it",
                    root.display()
                ));
            }
        }
    }
    Ok(Target { folder, chosen })
}

/// What a move would do, with whether it can start.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioHomeMovePreview")]
pub struct PreviewResponse {
    #[serde(flatten)]
    pub preview: MovePreview,
    /// Whether the new folder's volume has room for the files to copy.
    /// `true` when the server cannot read the free space.
    pub enough_space: bool,
}

fn preview_of(
    registry_path: &FsPath,
    database: &str,
    current: &FsPath,
    target: &Target,
    keep_folder: bool,
) -> Result<PreviewResponse, AppError> {
    if keep_folder {
        studio_home::check_folder(&target.folder)
    } else {
        studio_home::could_use_folder(&target.folder)
    }
    .map_err(|error| AppError::BadRequest(error.to_string()))?;
    let journal = load_journal(registry_path, database)?
        .filter(|journal| same_folder(&journal.to, &target.folder));
    let preview = studio_home::preview(current, &target.folder, journal.as_ref())
        .map_err(|error| AppError::BadRequest(format!("{error:#}")))?;
    Ok(PreviewResponse {
        enough_space: preview.free_bytes.is_none_or(|free| free >= preview.bytes),
        preview,
    })
}

/// `POST /studio-home/preview`: what moving the files to a folder would
/// do. Nothing is moved, and a folder the check had to create is removed.
pub async fn preview_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Json(request): Json<FolderRequest>,
) -> Result<Json<ApiResponse<PreviewResponse>>, AppError> {
    require_database_management_allowed(&state)?;
    let registry_path = require_registry_path(&state)?;
    // A move from a folder that is not there would find nothing to copy
    // and leave the pictures behind.
    let current = usable_folder(&state, &ctx.id, &ctx.studio_home)?;
    let database = ctx.id.clone();
    let preview_state = Arc::clone(&state);
    let preview = tokio::task::spawn_blocking(move || {
        let target = target(
            &registry_path,
            &preview_state.storage_roots,
            &database,
            &current,
            &request.folder,
        )?;
        if same_folder(&target.folder, &current) {
            return Err(AppError::BadRequest(format!(
                "This database's PSF Studio files are already in {}",
                current.display()
            )));
        }
        preview_of(&registry_path, &database, &current, &target, false)
    })
    .await
    .map_err(|error| AppError::InternalError(format!("the preview failed: {error}")))??;
    Ok(Json(ApiResponse::success(preview)))
}

/// `POST /studio-home/move`: moves the files to a folder and switches the
/// database to it. With a stopped move to that folder, finishes it. The
/// move runs as a job; `GET /studio-home` reports it.
pub async fn move_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Json(request): Json<FolderRequest>,
) -> Result<Json<ApiResponse<StudioHomeResponse>>, AppError> {
    require_database_management_allowed(&state)?;
    let registry_path = require_registry_path(&state)?;
    let current = usable_folder(&state, &ctx.id, &ctx.studio_home)?;
    let database = ctx.id.clone();
    let job_state = Arc::clone(&state);
    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        let state = job_state;
        if state.studio.home_moves.is_running(&database) {
            return Err(AppError::Conflict(
                "A move of this database's PSF Studio files is already running".into(),
            ));
        }
        let target = target(
            &registry_path,
            &state.storage_roots,
            &database,
            &current,
            &request.folder,
        )?;
        let stopped = load_journal(&registry_path, &database)?;
        if let Some(journal) = &stopped
            && !same_folder(&journal.to, &target.folder)
        {
            return Err(AppError::Conflict(format!(
                "A move to {} stopped part way. Finish or undo that move before choosing \
                 another folder.",
                journal.to.display()
            )));
        }
        let switched = same_folder(&target.folder, &current);
        if switched && stopped.is_none() {
            return Err(AppError::BadRequest(format!(
                "This database's PSF Studio files are already in {}",
                current.display()
            )));
        }
        let journal = match stopped {
            Some(journal) => journal,
            None => {
                let preview = preview_of(&registry_path, &database, &current, &target, true)?;
                if preview.preview.conflicts > 0 {
                    return Err(AppError::Conflict(format!(
                        "{} already holds {} with other contents, such as {}. Nothing was \
                         moved: a file is never overwritten. Choose an empty folder, or move \
                         those files away first.",
                        target.folder.display(),
                        if preview.preview.conflicts == 1 {
                            "1 file".to_string()
                        } else {
                            format!("{} files", preview.preview.conflicts)
                        },
                        preview.preview.conflicting_files[0]
                    )));
                }
                if !preview.enough_space {
                    return Err(AppError::BadRequest(format!(
                        "{} has too little free space for the files to move. Nothing was moved.",
                        target.folder.display()
                    )));
                }
                let path = studio_home::journal_path(&registry_path, &database)
                    .map_err(|error| AppError::BadRequest(error.to_string()))?;
                Journal::begin(&path, &current, &target.folder, unix_now())
                    .map_err(|error| AppError::InternalError(format!("{error:#}")))?
            }
        };
        start(
            &state,
            &database,
            registry_path,
            journal,
            target.chosen,
            switched,
        )
    })
    .await
    .map_err(|error| AppError::InternalError(format!("starting the move failed: {error}")))??;
    respond(&state, &ctx).await
}

/// Starts the runner thread of a move. `switched` is whether the database
/// already uses the journal's new folder, so only old copies remain.
fn start(
    state: &Arc<AppState>,
    database: &str,
    registry_path: PathBuf,
    journal: Journal,
    chosen: Option<PathBuf>,
    switched: bool,
) -> Result<(), AppError> {
    let stage = if switched {
        MoveStage::RemovingOld
    } else {
        MoveStage::Copying
    };
    {
        // Taken with the lock every save holds, so no save is part way
        // through when the copy begins, and every later save is refused.
        let _no_save_under_way = state.studio.documents_write.lock().unwrap();
        if !state
            .studio
            .home_moves
            .begin(database, &journal.from, &journal.to, stage)
        {
            return Err(AppError::Conflict(
                "A move of this database's PSF Studio files is already running".into(),
            ));
        }
    }
    // The caller read the journal before this move took its place. An undo
    // that ended in between removed the journal and the copied files, and
    // its move is not carried on.
    if !journal.is_open() {
        let undone = format!(
            "The move to {} was undone. Preview the move to start it again.",
            journal.to.display()
        );
        state.studio.home_moves.end(database, Ok(undone.clone()));
        return Err(AppError::Conflict(undone));
    }
    let (state, database) = (Arc::clone(state), database.to_string());
    let spawned = std::thread::Builder::new()
        .name("studio-home-move".to_string())
        .spawn({
            let (state, database) = (Arc::clone(&state), database.clone());
            move || {
                let outcome = run(&state, &database, &registry_path, journal, chosen, switched)
                    .map_err(|error| format!("{error:#}"));
                if let Err(error) = &outcome {
                    tracing::warn!(db = %database, "Moving PSF Studio files failed: {error}");
                }
                state.studio.home_moves.end(&database, outcome);
            }
        });
    if let Err(error) = spawned {
        state
            .studio
            .home_moves
            .end(&database, Err(format!("the move could not start: {error}")));
        return Err(AppError::InternalError(format!(
            "the move could not start: {error}"
        )));
    }
    Ok(())
}

/// The whole move, on its runner thread. Returns the note Settings shows.
fn run(
    state: &Arc<AppState>,
    database: &str,
    registry_path: &FsPath,
    mut journal: Journal,
    chosen: Option<PathBuf>,
    switched: bool,
) -> anyhow::Result<String> {
    // A person started it.
    let _interactive = state.begin_named_interactive_job("a PSF Studio folder move");
    let moves = &state.studio.home_moves;
    if !switched {
        let copied = studio_home::copy(
            &mut journal,
            &|| moves.stop_requested(database),
            &mut |progress| moves.update(database, |running| running.progress = progress),
        )
        .map_err(|error| {
            anyhow::anyhow!(
                "{error:#}. The files are still in {} and in use there. Finish the move to try \
                 again, or undo it.",
                journal.from.display()
            )
        })?;
        if copied == Copied::Stopped {
            return Ok(format!(
                "The move to {} was stopped. The files are still in {} and in use there.",
                journal.to.display(),
                journal.from.display()
            ));
        }
        switch(state, database, registry_path, chosen)?;
        moves.update(database, |running| running.stage = MoveStage::RemovingOld);
    }
    let left = studio_home::remove_moved(&journal)?;
    let note = if left == 0 {
        format!(
            "Moved this database's PSF Studio files from {} to {}.",
            journal.from.display(),
            journal.to.display()
        )
    } else {
        format!(
            "This database's PSF Studio files are now in {}. {left} file{} in {} had no copy \
             there and stayed.",
            journal.to.display(),
            if left == 1 { "" } else { "s" },
            journal.from.display()
        )
    };
    journal.finish()?;
    Ok(note)
}

/// Points the database at its new folder: in the registry file, then in
/// the live context, while no Studio document request runs.
fn switch(
    state: &Arc<AppState>,
    database: &str,
    registry_path: &FsPath,
    chosen: Option<PathBuf>,
) -> anyhow::Result<()> {
    let _stop_waits = state.shutdown.hold("a PSF Studio folder move");
    let _registry = state.registry.write.blocking_lock();
    let mut registry = DbRegistry::load_or_init(registry_path)?;
    let entry = registry
        .databases
        .iter_mut()
        .find(|entry| entry.id == database)
        .ok_or_else(|| anyhow::anyhow!("the database {database} is no longer in the registry"))?;
    entry.studio_dir = chosen
        .as_ref()
        .map(|folder| folder.to_string_lossy().into_owned());
    let context = state
        .get_database(database)
        .ok_or_else(|| anyhow::anyhow!("the database {database} is no longer open"))?;
    let _no_request_under_way = state.studio.documents_write.lock().unwrap();
    registry.save(registry_path)?;
    context.studio_home.set(chosen);
    Ok(())
}

/// `POST /studio-home/move/stop`: asks the running move to stop after the
/// file it is copying. A move that already switched the database finishes.
pub async fn stop_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
) -> Result<Json<ApiResponse<StudioHomeResponse>>, AppError> {
    require_database_management_allowed(&state)?;
    state
        .studio
        .home_moves
        .update(&ctx.id, |running| running.stop_requested = true);
    respond(&state, &ctx).await
}

/// `POST /studio-home/move/undo`: undoes a move that stopped before the
/// database was switched. Removes from the new folder the files the move
/// wrote; the folder in use is not touched.
pub async fn undo_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
) -> Result<Json<ApiResponse<StudioHomeResponse>>, AppError> {
    require_database_management_allowed(&state)?;
    let registry_path = require_registry_path(&state)?;
    let current = folder_in_use(&state, &ctx.id, &ctx.studio_home)?;
    let database = ctx.id.clone();
    let undo_state = Arc::clone(&state);
    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        let state = undo_state;
        if state.studio.home_moves.is_running(&database) {
            return Err(AppError::Conflict(
                "Stop the running move before undoing it".into(),
            ));
        }
        // Held until the undo ends, so no move starts from the same
        // journal meanwhile. The journal is read after this, so it is the
        // journal as the last move left it.
        let Some(_undoing) = state.studio.home_moves.begin_undo(&database) else {
            return Err(AppError::Conflict(
                "This move is already being finished or undone".into(),
            ));
        };
        let Some(journal) = load_journal(&registry_path, &database)? else {
            return Err(AppError::NotFoundMessage(
                "No move of this database's PSF Studio files is stopped".into(),
            ));
        };
        if same_folder(&journal.to, &current) {
            return Err(AppError::Conflict(format!(
                "This database already uses {}. Finish the move to remove the old copies, or \
                 move the files back.",
                current.display()
            )));
        }
        let removed = studio_home::undo(&journal)
            .map_err(|error| AppError::InternalError(format!("{error:#}")))?;
        let note = format!(
            "Undid the move to {}: removed the {removed} file{} it had copied. The files are \
             in {}.",
            journal.to.display(),
            if removed == 1 { "" } else { "s" },
            journal.from.display()
        );
        journal
            .finish()
            .map_err(|error| AppError::InternalError(format!("{error:#}")))?;
        state.studio.home_moves.end(&database, Ok(note));
        Ok(())
    })
    .await
    .map_err(|error| AppError::InternalError(format!("undoing the move failed: {error}")))??;
    respond(&state, &ctx).await
}

/// Why a database's id cannot change now, if it cannot: a move of its
/// Studio files is running or stopped, and its journal is kept by id.
pub fn refuse_rename(
    state: &AppState,
    registry_path: &FsPath,
    database: &str,
) -> Result<(), AppError> {
    if state.studio.home_moves.is_running(database)
        || load_journal(registry_path, database)?.is_some()
    {
        return Err(AppError::BadRequest(
            "Finish or undo the move of this database's PSF Studio files before changing its \
             URL name."
                .into(),
        ));
    }
    Ok(())
}

/// Renames a database's default Studio folder when the database gets a new
/// id, so its pictures stay with it. A chosen folder does not depend on the
/// id and is left. Returns what went wrong, if anything did.
pub fn follow_rename(registry_path: &FsPath, old_id: &str, new_id: &str) -> Option<String> {
    let old = studio_home::default_folder(registry_path, old_id).ok()?;
    let new = studio_home::default_folder(registry_path, new_id).ok()?;
    if !old.exists() {
        return None;
    }
    if new.exists() {
        return Some(format!(
            "{} already exists, so the PSF Studio files stayed in {}",
            new.display(),
            old.display()
        ));
    }
    std::fs::rename(&old, &new)
        .err()
        .map(|error| format!("moving {} to {}: {error}", old.display(), new.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry_with(folder: &FsPath, databases: serde_json::Value) -> PathBuf {
        let path = folder.join("config.json");
        std::fs::write(
            &path,
            serde_json::json!({ "schema_version": 2, "databases": databases }).to_string(),
        )
        .unwrap();
        path
    }

    fn entry(id: &str, studio_dir: Option<&FsPath>) -> serde_json::Value {
        let mut entry = serde_json::json!({
            "id": id, "name": format!("Rig {id}"), "db_path": format!("/data/{id}.sqlite"),
            "image_dirs": ["/images"]
        });
        if let Some(folder) = studio_dir {
            entry["studio_dir"] = serde_json::json!(folder);
        }
        entry
    }

    fn refusal(result: Result<Target, AppError>) -> String {
        match result {
            Err(AppError::BadRequest(message)) => message,
            Err(_) => panic!("another error"),
            Ok(target) => panic!("accepted {}", target.folder.display()),
        }
    }

    #[test]
    fn a_folder_is_refused_when_it_overlaps_the_folder_in_use_or_another_databases() {
        let folder = tempfile::tempdir().unwrap();
        let theirs = folder.path().join("tank").join("other");
        let registry = registry_with(
            folder.path(),
            serde_json::json!([entry("main", None), entry("other", Some(&theirs))]),
        );
        let current = studio_home::default_folder(&registry, "main").unwrap();
        let roots = StorageRoots::single(folder.path().join("cache"));

        // Blank is the default folder, kept as no choice.
        let elsewhere = folder.path().join("elsewhere");
        let default = target(&registry, &roots, "main", &elsewhere, "  ").unwrap();
        assert_eq!(default.folder, current);
        assert_eq!(default.chosen, None);
        let chosen = folder.path().join("tank").join("main");
        let accepted = target(
            &registry,
            &roots,
            "main",
            &current,
            chosen.to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(accepted.chosen.as_deref(), Some(chosen.as_path()));

        let message = refusal(target(&registry, &roots, "main", &current, "studio"));
        assert!(message.contains("studio") && message.contains("not an absolute path"));
        let inside = current.join("inner");
        let message = refusal(target(
            &registry,
            &roots,
            "main",
            &current,
            inside.to_str().unwrap(),
        ));
        assert!(message.contains(&inside.display().to_string()), "{message}");
        assert!(message.contains("inside the folder in use"), "{message}");
        // Another database's folder, chosen or default, and a folder in it.
        let message = refusal(target(
            &registry,
            &roots,
            "main",
            &current,
            theirs.to_str().unwrap(),
        ));
        assert!(message.contains("Rig other"), "{message}");
        assert!(message.contains(&theirs.display().to_string()), "{message}");
        let below = theirs.join("files");
        assert!(refusal(target(
            &registry,
            &roots,
            "main",
            &current,
            below.to_str().unwrap()
        ))
        .contains("Rig other"));
        assert!(refusal(target(
            &registry,
            &roots,
            "other",
            &theirs,
            current.to_str().unwrap()
        ))
        .contains("Rig main"));
    }

    #[test]
    fn a_folder_is_refused_when_it_overlaps_an_image_folder_or_server_storage() {
        let folder = tempfile::tempdir().unwrap();
        let images = folder.path().join("frames").join("main");
        let their_images = folder.path().join("frames").join("other");
        let mut main = entry("main", None);
        main["image_dirs"] = serde_json::json!([images]);
        let mut other = entry("other", None);
        other["image_dirs"] = serde_json::json!([their_images]);
        let registry = registry_with(folder.path(), serde_json::json!([main, other]));
        let current = studio_home::default_folder(&registry, "main").unwrap();
        let roots = StorageRoots {
            cache: folder.path().join("cache"),
            stacks: folder.path().join("stacks"),
            calibration: folder.path().join("calibration"),
        };
        let refused = |requested: &FsPath| {
            refusal(target(
                &registry,
                &roots,
                "main",
                &current,
                requested.to_str().unwrap(),
            ))
        };

        // The image folder itself, a folder in it, and a folder that holds
        // it. The message shows the image folder and its database.
        for requested in [
            images.clone(),
            images.join("M31").join("studio"),
            folder.path().join("frames"),
        ] {
            let message = refused(&requested);
            assert!(
                message.contains(&requested.display().to_string()),
                "{message}"
            );
            assert!(message.contains(&images.display().to_string()), "{message}");
            assert!(message.contains("Rig main"), "{message}");
        }
        // Another database's image folder is refused the same way.
        let message = refused(&their_images.join("studio"));
        assert!(
            message.contains(&their_images.display().to_string()),
            "{message}"
        );
        assert!(message.contains("Rig other"), "{message}");
        // Each of the server's storage folders, and a folder in one.
        for (root, holds) in [
            (&roots.cache, "cache"),
            (&roots.stacks, "stacks"),
            (&roots.calibration, "calibration masters"),
        ] {
            for requested in [root.clone(), root.join("main").join("studio")] {
                let message = refused(&requested);
                assert!(message.contains(&root.display().to_string()), "{message}");
                assert!(message.contains(holds), "{message}");
            }
        }
        // A folder beside them is accepted, and so is the default folder
        // wherever the storage folders are.
        let beside = folder.path().join("studio");
        let accepted = target(
            &registry,
            &roots,
            "main",
            &current,
            beside.to_str().unwrap(),
        );
        assert_eq!(accepted.unwrap().chosen.as_deref(), Some(beside.as_path()));
        let around = StorageRoots::single(folder.path());
        let default = target(&registry, &around, "main", &beside, "").unwrap();
        assert_eq!((default.folder, default.chosen), (current, None));
    }

    #[test]
    fn a_chosen_folder_that_is_not_there_is_reported_and_not_created() {
        let folder = tempfile::tempdir().unwrap();
        let state = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
        state
            .registry
            .set_path(Some(folder.path().join("config.json")));
        let home = StudioHome::default();

        // The default folder need not exist: it is made on the first save.
        let default = response(&state, "test", &home).unwrap();
        assert!(default.is_default);
        assert_eq!(default.folder_error, None);
        assert!(usable_folder(&state, "test", &home).is_ok());

        // A chosen folder on a drive that is not connected.
        let chosen = folder.path().join("drive").join("studio");
        home.set(Some(chosen.clone()));
        let missing = response(&state, "test", &home).unwrap();
        assert_eq!(missing.folder, chosen.display().to_string());
        assert_eq!(missing.usage, Usage::default());
        let message = missing
            .folder_error
            .expect("the missing folder is reported");
        assert!(message.contains(&chosen.display().to_string()), "{message}");
        assert!(message.contains("connect the drive"), "{message}");
        let Err(AppError::Busy(refusal)) = usable_folder(&state, "test", &home) else {
            panic!("a missing chosen folder is answered 503");
        };
        assert_eq!(refusal, message);
        assert!(!folder.path().join("drive").exists(), "nothing is created");

        // Once the drive is back, the folder is read.
        std::fs::create_dir_all(&chosen).unwrap();
        assert_eq!(response(&state, "test", &home).unwrap().folder_error, None);
        assert_eq!(usable_folder(&state, "test", &home).unwrap(), chosen);
    }

    #[test]
    fn an_undo_and_a_move_do_not_run_at_once() {
        let moves = StudioHomeMoves::default();
        let (from, to) = (FsPath::new("/old"), FsPath::new("/new"));
        let undoing = moves.begin_undo("test").expect("nothing else runs");
        assert!(moves.begin_undo("test").is_none(), "one undo at a time");
        assert!(
            !moves.begin("test", from, to, MoveStage::Copying),
            "Finish does not start while Undo removes files"
        );
        // An undo is not a running move: no job row, and saves go on.
        assert!(!moves.is_running("test"));
        assert!(moves.running().is_empty());
        // Another database is not held up.
        assert!(moves.begin_undo("other").is_some());
        drop(undoing);
        assert!(moves.begin("test", from, to, MoveStage::Copying));
        assert!(
            moves.begin_undo("test").is_none(),
            "Undo does not start while a move runs"
        );
        moves.end("test", Ok("Moved.".to_string()));
        assert!(moves.begin_undo("test").is_some());
    }

    #[test]
    fn the_default_folder_follows_a_database_s_new_id() {
        let folder = tempfile::tempdir().unwrap();
        let registry = folder.path().join("config.json");
        // A database with no Studio files has nothing to rename.
        assert_eq!(follow_rename(&registry, "old", "new"), None);
        let old = studio_home::default_folder(&registry, "old").unwrap();
        std::fs::create_dir_all(old.join("files")).unwrap();
        std::fs::write(old.join("files").join("aaaa"), b"pixels").unwrap();
        assert_eq!(follow_rename(&registry, "old", "new"), None);
        let new = studio_home::default_folder(&registry, "new").unwrap();
        assert_eq!(
            std::fs::read(new.join("files").join("aaaa")).unwrap(),
            b"pixels"
        );
        assert!(!old.exists());
        // A folder already there is not merged or replaced.
        std::fs::create_dir_all(&old).unwrap();
        let failure = follow_rename(&registry, "old", "new").unwrap();
        assert!(failure.contains("already exists"), "{failure}");
        assert!(old.is_dir());
    }

    #[test]
    fn a_running_move_refuses_saves_and_a_second_move() {
        let state = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
        let (from, to) = (FsPath::new("/old"), FsPath::new("/new"));
        assert!(refuse_write_during_move(&state, "test").is_ok());
        assert!(state
            .studio
            .home_moves
            .begin("test", from, to, MoveStage::Copying));
        assert!(!state
            .studio
            .home_moves
            .begin("test", from, to, MoveStage::Copying));
        let Err(AppError::Busy(message)) = refuse_write_during_move(&state, "test") else {
            panic!("a save during a move is refused as busy");
        };
        assert!(message.contains("/new"), "{message}");
        // Another database is not held up.
        assert!(refuse_write_during_move(&state, "other").is_ok());
        assert!(!state.studio.home_moves.stop_requested("test"));
        state
            .studio
            .home_moves
            .update("test", |running| running.stop_requested = true);
        assert!(state.studio.home_moves.stop_requested("test"));
        assert_eq!(state.studio.home_moves.running().len(), 1);
        state
            .studio
            .home_moves
            .end("test", Ok("Moved.".to_string()));
        assert!(refuse_write_during_move(&state, "test").is_ok());
        assert_eq!(
            state.studio.home_moves.last("test"),
            (Some("Moved.".to_string()), None)
        );
    }
}
