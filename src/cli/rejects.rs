//! Arguments of the commands that move, remove, restore and filter rejected frames.

use super::*;
use psf_stacking::ids::{ProjectId, TargetId};

/// The options of `psf-guard move-rejects`.
#[derive(clap::Args)]
pub struct MoveRejectsArgs {
    /// Slug of the database (from the registry) to operate on.
    #[arg(long)]
    pub db: String,

    /// Perform a dry run (print the plan; no files moved, no DB writes —
    /// the `psf_guard_archive` table is not created in dry-run mode).
    #[arg(long)]
    pub dry_run: bool,

    /// Override the archive segment name (default `REJECT`).
    #[arg(long)]
    pub reject_segment: Option<String>,

    /// Override the depth at which the segment is inserted (default 1 —
    /// just below the project folder).
    #[arg(long)]
    pub reject_depth: Option<u32>,

    /// Override the sidecar extension list (comma-separated, e.g.
    /// `.json,.txt`). Frame containers are refused: they have their own
    /// grade and never travel as another frame's companion.
    #[arg(long, value_delimiter = ',')]
    pub sidecar_exts: Option<Vec<String>>,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory). Useful for dev/test isolation.
    #[arg(long)]
    pub registry: Option<String>,

    /// Filter by project name (substring match)
    #[arg(short, long)]
    pub project: Option<String>,

    /// Filter by target name (substring match)
    #[arg(short, long)]
    pub target: Option<String>,

    /// Verbose: print per-image trace including paths that didn't match.
    #[arg(short, long)]
    pub verbose: bool,

    /// Move the files of calibration frames kept out by hand, in place of
    /// rejected lights. Each frame's record follows its file.
    #[arg(long, conflicts_with_all = ["project", "target"])]
    pub calibration: bool,
}

/// The options of `psf-guard restore-rejects`.
#[derive(clap::Args)]
pub struct RestoreRejectsArgs {
    /// Slug of the database (from the registry) to operate on.
    #[arg(long)]
    pub db: String,

    /// Restore every archived row regardless of current grade.
    #[arg(long)]
    pub all: bool,

    /// Restore only this acquiredimage Id (regardless of grade).
    #[arg(long)]
    pub image_id: Option<i64>,

    /// Restore only this acquiredimage guid (regardless of grade).
    #[arg(long)]
    pub guid: Option<String>,

    /// Perform a dry run (print the plan; no files moved, no DB writes).
    #[arg(long)]
    pub dry_run: bool,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory). Useful for dev/test isolation.
    #[arg(long)]
    pub registry: Option<String>,

    /// Verbose: print per-image trace.
    #[arg(short, long)]
    pub verbose: bool,

    /// Bring back archived calibration files, in place of lights. Without
    /// `--all`, only frames no longer kept out by hand come back.
    #[arg(long, conflicts_with_all = ["image_id", "guid"])]
    pub calibration: bool,
}

/// The options of `psf-guard remove-rejects`.
#[derive(clap::Args)]
pub struct RemoveRejectsArgs {
    /// Slug of the database (from the registry) to operate on.
    #[arg(long)]
    pub db: String,

    /// Remove only frames rejected at least this many days ago.
    #[arg(long, default_value_t = psf_guard_frames::commands::reject_removal::DEFAULT_MIN_AGE_DAYS)]
    pub days: u32,

    /// Keep removed files in the trash this many days before
    /// `empty-reject-trash` may delete them.
    #[arg(long, default_value_t = psf_guard_frames::commands::reject_removal::DEFAULT_RETENTION_DAYS)]
    pub retention_days: u32,

    /// Only this project (by Id).
    #[arg(long)]
    pub project_id: Option<ProjectId>,

    /// Only this target (by Id).
    #[arg(long)]
    pub target_id: Option<TargetId>,

    /// Remove the frames shown; without it nothing changes.
    #[arg(long)]
    pub apply: bool,

    /// The server's cache root (the `--cache-dir` the server runs
    /// with); the removed frames' cache files under it are deleted.
    #[arg(long, default_value = "./cache")]
    pub cache_dir: String,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory).
    #[arg(long)]
    pub registry: Option<String>,
}

/// The options of `psf-guard restore-removed`.
#[derive(clap::Args)]
pub struct RestoreRemovedArgs {
    /// Slug of the database (from the registry) to operate on.
    #[arg(long)]
    pub db: String,

    /// The removal batch to restore, as `list-removed` shows it.
    #[arg(long)]
    pub batch: Option<String>,

    /// A removed frame's GUID; repeat for several.
    #[arg(long)]
    pub guid: Vec<String>,

    /// The server's cache root (the `--cache-dir` the server runs
    /// with); a restored frame given a new row Id must not find another
    /// frame's cache files there.
    #[arg(long, default_value = "./cache")]
    pub cache_dir: String,

    /// Path to the database registry JSON file.
    #[arg(long)]
    pub registry: Option<String>,
}

// The options of `psf-guard filter-rejected`. Not a doc comment: the command
// has no description, and clap would show a doc comment here as one.
#[derive(clap::Args)]
pub struct FilterRejectedArgs {
    /// Database file to use
    pub database: String,

    /// Base directory containing the image files
    pub base_dir: String,

    /// Perform a dry run (show what would be moved without actually moving)
    #[arg(long)]
    pub dry_run: bool,

    /// Filter by project name
    #[arg(short, long)]
    pub project: Option<String>,

    /// Filter by target name
    #[arg(short, long)]
    pub target: Option<String>,

    /// Enable verbose output for debugging path issues
    #[arg(short, long)]
    pub verbose: bool,

    #[command(flatten)]
    pub stat_options: StatisticalOptions,
}
