//! Moves of a catalog's Studio pictures to another folder, while they run.
//! The server's Studio folder routes start, stop and undo them; this
//! keeps one move or undo per catalog at a time.

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

use crate::studio_home::CopyProgress;
use psf_stacking::ids::DatabaseId;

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
pub struct StudioHomeMoves(Mutex<HashMap<DatabaseId, MoveState>>);

impl StudioHomeMoves {
    fn with<T>(&self, database: &DatabaseId, change: impl FnOnce(&mut MoveState) -> T) -> T {
        let mut moves = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        change(moves.entry(database.clone()).or_default())
    }

    /// Whether a move of the database's files runs now.
    pub fn is_running(&self, database: &DatabaseId) -> bool {
        self.with(database, |state| state.running.is_some())
    }

    /// Marks a move as running. `false` when one already runs, or when an
    /// undo is removing a stopped move's files.
    pub fn begin(
        &self,
        database: &DatabaseId,
        from: &FsPath,
        to: &FsPath,
        stage: MoveStage,
    ) -> bool {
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
    pub fn begin_undo(&self, database: &DatabaseId) -> Option<Undoing<'_>> {
        self.with(database, |state| {
            if state.running.is_some() || state.undoing {
                return false;
            }
            state.undoing = true;
            true
        })
        .then(|| Undoing {
            moves: self,
            database: database.clone(),
        })
    }

    pub fn update(&self, database: &DatabaseId, change: impl FnOnce(&mut RunningMove)) {
        self.with(database, |state| {
            if let Some(running) = state.running.as_mut() {
                change(running);
            }
        });
    }

    pub fn stop_requested(&self, database: &DatabaseId) -> bool {
        self.with(database, |state| {
            state
                .running
                .as_ref()
                .is_some_and(|running| running.stop_requested)
        })
    }

    pub fn end(&self, database: &DatabaseId, outcome: Result<String, String>) {
        self.with(database, |state| {
            state.running = None;
            match outcome {
                Ok(note) => state.last_note = Some(note),
                Err(error) => state.last_error = Some(error),
            }
        });
    }

    pub fn running_move(&self, database: &DatabaseId) -> Option<RunningMove> {
        self.with(database, |state| state.running.clone())
    }

    pub fn last(&self, database: &DatabaseId) -> (Option<String>, Option<String>) {
        self.with(database, |state| {
            (state.last_note.clone(), state.last_error.clone())
        })
    }

    /// Every running move, for the job line.
    pub fn running(&self) -> Vec<(DatabaseId, RunningMove)> {
        let moves = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut running: Vec<(DatabaseId, RunningMove)> = moves
            .iter()
            .filter_map(|(database, state)| Some((database.clone(), state.running.clone()?)))
            .collect();
        running.sort_by(|left, right| left.0.cmp(&right.0));
        running
    }
}

/// An undo under way. Dropping it lets the next move or undo begin.
pub struct Undoing<'a> {
    moves: &'a StudioHomeMoves,
    database: DatabaseId,
}

impl Drop for Undoing<'_> {
    fn drop(&mut self) {
        self.moves
            .with(&self.database, |state| state.undoing = false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_undo_and_a_move_do_not_run_at_once() {
        let moves = StudioHomeMoves::default();
        let (from, to) = (FsPath::new("/old"), FsPath::new("/new"));
        let undoing = moves
            .begin_undo(&DatabaseId::from("test"))
            .expect("nothing else runs");
        assert!(
            moves.begin_undo(&DatabaseId::from("test")).is_none(),
            "one undo at a time"
        );
        assert!(
            !moves.begin(&DatabaseId::from("test"), from, to, MoveStage::Copying),
            "Finish does not start while Undo removes files"
        );
        // An undo is not a running move: no job row, and saves go on.
        assert!(!moves.is_running(&DatabaseId::from("test")));
        assert!(moves.running().is_empty());
        // Another database is not held up.
        assert!(moves.begin_undo(&DatabaseId::from("other")).is_some());
        drop(undoing);
        assert!(moves.begin(&DatabaseId::from("test"), from, to, MoveStage::Copying));
        assert!(
            moves.begin_undo(&DatabaseId::from("test")).is_none(),
            "Undo does not start while a move runs"
        );
        moves.end(&DatabaseId::from("test"), Ok("Moved.".to_string()));
        assert!(moves.begin_undo(&DatabaseId::from("test")).is_some());
    }
}
