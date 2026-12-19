//! Folder layout below each database's storage roots.
//!
//! A database keeps three roots on [`DatabaseContext`]:
//! - `cache_dir_path`: per-image results (previews, star lists, astrometry,
//!   satellites, spatial metrics, stats);
//! - `stack_root`: [`STACKS`], [`STACK_PROCESSING`], [`STACK_SCRATCH`] and
//!   [`WBPP_RUNS`];
//! - `calibration_root`: [`CALIBRATION_MASTERS`].
//!
//! Every path below a root goes through this module, so a folder name lives
//! in one place.
//!
//! [`DatabaseContext`]: super::database_context::DatabaseContext

use std::path::{Path, PathBuf};

/// WBPP work folders when neither the settings nor the database name one,
/// below the stack root.
pub const WBPP_RUNS: &str = "wbpp";
/// Built calibration masters, below the calibration root.
pub use psf_stacking::hosted::{calibration_masters, CALIBRATION_MASTERS};

/// Pictures of raw calibration frames, and the session medians they are
/// compared with, below the cache root.
pub const CALIBRATION_PREVIEWS: &str = "calibration-previews";
/// Image preview folders below the cache root, which the disk budget culls
/// first.
pub const PREVIEW_CATEGORIES: [&str; 4] = ["previews", "annotated", "stars", CALIBRATION_PREVIEWS];
/// Preview folders whose files carry the configured image encoding.
pub const ENCODED_PREVIEW_CATEGORIES: [&str; 2] = ["previews", "annotated"];

pub use psf_stacking::hosted::{
    stack_folder, stack_kind, stack_processing, stack_scratch, stacks, STACKS, STACK_PROCESSING,
    STACK_SCRATCH,
};

use psf_guard_core::config::{FolderSource, StorageConfig, StorageKind, StorageRoots};

/// The folders `kind` owns below each database's slug folder. The cache
/// owns everything the other two do not.
pub fn database_folders(kind: StorageKind) -> &'static [&'static str] {
    match kind {
        StorageKind::Cache => &[],
        StorageKind::Stacks => &[STACKS, STACK_PROCESSING, WBPP_RUNS],
        StorageKind::Calibration => &[CALIBRATION_MASTERS],
    }
}

/// The moves to record when Settings saves new folders: one per folder
/// whose next path differs from the one in use, unless the config file
/// fixes that folder. Paths are absolute, so a changed working directory
/// cannot make a move look necessary or unnecessary.
pub fn planned_moves(
    in_use: &StorageRoots,
    next: &StorageRoots,
    sources: &[FolderSource; 3],
) -> Vec<psf_guard_core::db_registry::StorageMove> {
    let text = |path: &Path| {
        psf_stacking::hosted::normalized(path)
            .to_string_lossy()
            .into_owned()
    };
    StorageKind::ALL
        .into_iter()
        .filter(|kind| sources[*kind as usize] != FolderSource::ServerConfig)
        .filter(|kind| !psf_stacking::hosted::same_folder(in_use.get(*kind), next.get(*kind)))
        .map(|kind| psf_guard_core::db_registry::StorageMove {
            kind,
            from: text(in_use.get(kind)),
            to: text(next.get(kind)),
        })
        .collect()
}

/// One line about a folder at the start, for the log and Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageNote {
    /// A folder moved as Settings asked.
    Moved(String),
    /// A folder stayed where it was, or the settings file could not be read
    /// or written, and why.
    Problem(String),
}

impl StorageNote {
    pub fn text(&self) -> &str {
        match self {
            StorageNote::Moved(text) | StorageNote::Problem(text) => text,
        }
    }
}

impl std::fmt::Display for StorageNote {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.text())
    }
}

/// What the server starts with, after any folder move.
#[derive(Debug)]
pub struct StartupStorage {
    pub roots: StorageRoots,
    /// One line per folder moved or kept back.
    pub notes: Vec<StorageNote>,
    /// Calibration master folders that moved, per database slug.
    pub calibration_moves: Vec<(String, PathBuf, PathBuf)>,
}

/// Work out the folders to run with and carry out the moves Settings asked
/// for. Runs before the databases open. Never fails the start: a folder that
/// cannot move or be created stays where it was, with a note saying why.
///
/// `allow_moves` is false for a server restarted inside a running desktop
/// app: the old server's background work may still be writing, so its moves
/// wait for the next full start and the folders they leave stay in use.
pub fn prepare(
    config: &StorageConfig,
    registry_path: Option<&Path>,
    allow_moves: bool,
) -> StartupStorage {
    let mut notes = Vec::new();
    let mut registry =
        match registry_path.map(psf_guard_core::db_registry::DbRegistry::load_or_init) {
            Some(Ok(registry)) => Some(registry),
            Some(Err(error)) => {
                notes.push(StorageNote::Problem(format!(
                    "Could not read the settings file, so folders chosen in Settings are not \
                 used: {error:#}"
                )));
                None
            }
            None => None,
        };
    let settings = registry
        .as_ref()
        .and_then(|registry| registry.storage.as_ref());
    let (wanted, sources) = config.resolve(settings);
    let recorded = settings
        .map(|settings| settings.moves.clone())
        .unwrap_or_default();

    let mut roots = wanted.clone();
    let mut moves = Vec::new();
    let mut kept = Vec::new();
    for pending in &recorded {
        // A folder the config file now fixes, or a choice changed since,
        // makes the recorded move moot.
        if sources[pending.kind as usize] == FolderSource::ServerConfig
            || !psf_stacking::hosted::same_folder(Path::new(&pending.to), wanted.get(pending.kind))
        {
            continue;
        }
        let step = relocate::Move {
            kind: pending.kind,
            from: pending.from.clone().into(),
            to: pending.to.clone().into(),
        };
        if allow_moves {
            moves.push(step);
        } else {
            notes.push(StorageNote::Problem(format!(
                "The {} stay in {} until PSF Guard restarts fully; then they move to {}.",
                pending.kind.label(),
                pending.from,
                pending.to
            )));
            roots.set(pending.kind, step.from);
            kept.push(pending.clone());
        }
    }
    let relocated = relocate::relocate(&moves, &mut roots);
    notes.extend(relocated.notes);
    for step in &moves {
        if !relocated.finished.contains(&step.kind) {
            kept.extend(
                recorded
                    .iter()
                    .filter(|pending| pending.kind == step.kind)
                    .cloned(),
            );
        }
    }

    for kind in StorageKind::ALL {
        let path = roots.get(kind).to_path_buf();
        if let Err(error) = std::fs::create_dir_all(&path) {
            notes.push(StorageNote::Problem(format!(
                "Could not create the {} folder {}: {error}",
                kind.label(),
                path.display()
            )));
        }
    }

    if let (Some(path), Some(registry)) = (registry_path, registry.as_mut())
        && kept != recorded
        && let Some(storage) = registry.storage.as_mut()
    {
        storage.moves = kept;
        if storage.is_empty() {
            registry.storage = None;
        }
        if let Err(error) = registry.save(path) {
            notes.push(StorageNote::Problem(format!(
                "Could not record the finished moves in {}: {error}",
                path.display()
            )));
        }
    }
    StartupStorage {
        roots,
        notes,
        calibration_moves: relocated.calibration_moves,
    }
}

pub mod relocate;

/// A folder for the log: a relative folder, such as the default `./cache`,
/// with the full path it is in, since it depends on the folder the server
/// was started in.
pub(crate) fn shown_with_full_path(folder: &Path) -> String {
    match std::path::absolute(folder) {
        Ok(full) if folder.is_relative() => {
            format!("{} ({})", folder.display(), full.display())
        }
        _ => folder.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_folder_is_shown_with_its_full_path() {
        let shown = shown_with_full_path(Path::new("./cache"));
        let full = std::env::current_dir().unwrap().join("cache");
        assert!(shown.starts_with("./cache ("), "{shown}");
        assert!(shown.contains(&full.display().to_string()), "{shown}");
        let absolute = std::env::temp_dir();
        assert_eq!(
            shown_with_full_path(&absolute),
            absolute.display().to_string()
        );
    }
    use psf_guard_core::db_registry::{DbRegistry, StorageMove, StorageSettings};

    #[test]
    fn the_config_file_wins_then_settings_then_the_cache() {
        let config = StorageConfig {
            calibration: Some("/fixed/masters".into()),
            ..StorageConfig::defaulting_to("/default")
        };
        let chosen = StorageSettings {
            cache_dir: Some("/chosen/cache".into()),
            calibration_dir: Some("/chosen/masters".into()),
            ..Default::default()
        };

        let (roots, sources) = config.resolve(Some(&chosen));

        assert_eq!(roots.cache, Path::new("/chosen/cache"));
        assert_eq!(roots.stacks, Path::new("/chosen/cache"));
        assert_eq!(roots.calibration, Path::new("/fixed/masters"));
        assert_eq!(
            sources,
            [
                FolderSource::Settings,
                FolderSource::Default,
                FolderSource::ServerConfig
            ]
        );
        let (defaults, _) = config.resolve(None);
        assert_eq!(defaults.cache, Path::new("/default"));
    }

    #[test]
    fn a_new_cache_plans_moves_for_every_folder_that_follows_it() {
        let in_use = StorageRoots::single("/old");
        let next = StorageRoots {
            calibration: "/masters".into(),
            ..StorageRoots::single("/new")
        };
        let sources = [
            FolderSource::Settings,
            FolderSource::Default,
            FolderSource::ServerConfig,
        ];

        let moves = planned_moves(&in_use, &next, &sources);

        assert_eq!(
            moves.iter().map(|step| step.kind).collect::<Vec<_>>(),
            vec![StorageKind::Cache, StorageKind::Stacks]
        );
        let text = |path: &str| {
            psf_stacking::hosted::normalized(Path::new(path))
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(moves[0].from, text("/old"));
        assert_eq!(moves[0].to, text("/new"));
    }

    fn registry_with(path: &Path, storage: StorageSettings) {
        DbRegistry {
            storage: Some(storage),
            ..Default::default()
        }
        .save(path)
        .unwrap();
    }

    #[test]
    fn a_recorded_move_runs_at_the_next_start_and_is_then_forgotten() {
        let temp = tempfile::tempdir().unwrap();
        let registry_path = temp.path().join("config.json");
        let cache = temp.path().join("cache");
        let stacks = temp.path().join("stacks");
        std::fs::create_dir_all(cache.join("db/stack-previews/job")).unwrap();
        std::fs::write(cache.join("db/stack-previews/job/manifest.json"), "{}").unwrap();
        registry_with(
            &registry_path,
            StorageSettings {
                stack_dir: Some(stacks.to_string_lossy().into_owned()),
                moves: vec![StorageMove {
                    kind: StorageKind::Stacks,
                    from: cache.to_string_lossy().into_owned(),
                    to: stacks.to_string_lossy().into_owned(),
                }],
                ..Default::default()
            },
        );
        let config = StorageConfig::defaulting_to(&cache);

        let started = prepare(&config, Some(&registry_path), true);

        assert_eq!(started.roots.stacks, stacks);
        assert_eq!(started.notes.len(), 1, "{:?}", started.notes);
        assert!(stacks.join("db/stack-previews/job/manifest.json").is_file());
        let storage = DbRegistry::load_or_init(&registry_path)
            .unwrap()
            .storage
            .unwrap();
        assert!(storage.moves.is_empty());
        assert_eq!(
            storage.stack_dir,
            Some(stacks.to_string_lossy().into_owned())
        );
    }

    #[test]
    fn a_restart_inside_the_app_keeps_the_old_folder_until_a_full_start() {
        let temp = tempfile::tempdir().unwrap();
        let registry_path = temp.path().join("config.json");
        let cache = temp.path().join("cache");
        let masters = temp.path().join("masters");
        std::fs::create_dir_all(cache.join("db/calibration-masters")).unwrap();
        std::fs::write(cache.join("db/calibration-masters/dark-a.fits"), "m").unwrap();
        registry_with(
            &registry_path,
            StorageSettings {
                calibration_dir: Some(masters.to_string_lossy().into_owned()),
                moves: vec![StorageMove {
                    kind: StorageKind::Calibration,
                    from: cache.to_string_lossy().into_owned(),
                    to: masters.to_string_lossy().into_owned(),
                }],
                ..Default::default()
            },
        );
        let config = StorageConfig::defaulting_to(&cache);

        let restarted = prepare(&config, Some(&registry_path), false);
        assert_eq!(restarted.roots.calibration, cache);
        assert!(cache.join("db/calibration-masters/dark-a.fits").is_file());

        let started = prepare(&config, Some(&registry_path), true);
        assert_eq!(started.roots.calibration, masters);
        assert!(masters.join("db/calibration-masters/dark-a.fits").is_file());
        assert_eq!(started.calibration_moves.len(), 1);
    }

    #[test]
    fn a_folder_changed_on_the_command_line_moves_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let registry_path = temp.path().join("config.json");
        let old = temp.path().join("old");
        std::fs::create_dir_all(old.join("db/previews")).unwrap();
        std::fs::write(old.join("db/previews/1.png"), "p").unwrap();
        let config = StorageConfig {
            cache: Some(temp.path().join("new")),
            ..StorageConfig::defaulting_to(&old)
        };

        let started = prepare(&config, Some(&registry_path), true);

        assert_eq!(started.roots, StorageRoots::single(temp.path().join("new")));
        assert!(old.join("db/previews/1.png").is_file());
        assert!(started.notes.is_empty(), "{:?}", started.notes);
    }
}
