//! Arguments of the `psf-guard sync` commands.

use super::*;

#[derive(Subcommand)]
pub enum SyncKind {
    /// Push grading state from one database into another (one-way, by guid).
    Grades(SyncGradesArgs),

    /// Sync with a remote PSF Guard over HTTP instead of a second local file.
    ///
    /// The other catalog lives on another machine, reached by URL and API key,
    /// which is the arrangement the remote sync protocol was built for. Every
    /// direction previews first: a push is reviewed by the peer, which writes
    /// nothing until the preview it issued is applied by name.
    ///
    /// The peer must have opened the catalog with a `[[remote_sync]]` block in
    /// its config, or Scheduler sync turned on under the database's Rig
    /// setup › Plugins.
    Remote(SyncRemoteArgs),

    /// Pull structure + captured images FROM a telescope DB INTO our local DB.
    ///
    /// Mirrors projects, targets (coordinates), exposure templates/plans, rule
    /// weights, and acquired images, matched by `guid` (TS schema v22+) with
    /// foreign keys remapped onto the destination's local Ids. The telescope
    /// wins for structure fields, but local grading is preserved: an existing
    /// image keeps its grade unless it is still Pending, in which case it
    /// adopts the telescope's grade. Push grades back with `sync grades`.
    Pull(SyncPullArgs),

    /// Push planning settings FROM our local DB INTO a telescope DB.
    ///
    /// Mirrors projects, targets, exposure templates/plans, and rule weights.
    /// It never copies captured images or grades. Existing telescope plan
    /// progress is kept; new plans start with zero acquired/accepted frames.
    Planning(SyncPlanningArgs),
}

/// The options of `psf-guard sync grades`.
#[derive(clap::Args)]
pub struct SyncGradesArgs {
    /// Source database (read-only): a registry slug or a path to a .sqlite file.
    #[arg(long)]
    pub from: String,

    /// Destination database (written): a registry slug or a path to a .sqlite file.
    #[arg(long)]
    pub to: String,

    /// Print the plan without writing to the destination.
    #[arg(long)]
    pub dry_run: bool,

    /// Only push rows whose SOURCE grade is this (pending|accepted|rejected).
    #[arg(long)]
    pub status: Option<String>,

    /// Restrict to source rows whose project name matches (substring).
    #[arg(short, long)]
    pub project: Option<String>,

    /// Restrict to source rows whose target name matches (substring).
    #[arg(short, long)]
    pub target: Option<String>,

    /// Path to the database registry JSON file (only consulted when
    /// --from/--to is a slug; defaults to the platform config directory).
    #[arg(long)]
    pub registry: Option<String>,

    /// Verbose: print a per-image trace of each grade transition.
    #[arg(short, long)]
    pub verbose: bool,
}

/// The options of `psf-guard sync remote`.
#[derive(clap::Args)]
pub struct SyncRemoteArgs {
    /// What to do: pull, push-planning, or push-grades. Pull merges the
    /// peer's structure and captures into the local database, keeping
    /// grades reviewed here.
    #[arg(long, value_parser = ["pull", "push-planning", "push-grades"])]
    pub direction: String,

    /// Local database: a registry slug or a path to a .sqlite file.
    #[arg(long)]
    pub local: String,

    /// Peer base URL, e.g. https://telescope.example:3000
    #[arg(long)]
    pub peer: String,

    /// Peer API key. Prefer --token-file or PSF_GUARD_SYNC_TOKEN: an
    /// argument is visible to every process on the machine.
    #[arg(long)]
    pub token: Option<String>,

    /// File holding the peer API key. Whitespace-trimmed.
    #[arg(long)]
    pub token_file: Option<String>,

    /// Which of the peer's catalogs to use. Defaults to the one its key
    /// opens, which is the only one it accepts anyway.
    #[arg(long)]
    pub peer_catalog: Option<String>,

    /// Print the plan without writing anything on either side.
    #[arg(long)]
    pub dry_run: bool,

    /// For push-grades: send every row, not only reviewed ones. Off by
    /// default so a Pending row here cannot erase a decision there.
    #[arg(long)]
    pub all_grades: bool,

    /// For pull: skip the (large) imagedata thumbnail BLOBs.
    #[arg(long)]
    pub no_image_data: bool,

    /// Path to the database registry JSON file (only consulted when
    /// --local is a slug; defaults to the platform config directory).
    #[arg(long)]
    pub registry: Option<String>,
}

/// The options of `psf-guard sync pull`.
#[derive(clap::Args)]
pub struct SyncPullArgs {
    /// Telescope database (source, read-only): a registry slug or a .sqlite path.
    #[arg(long)]
    pub from: String,

    /// Local database (destination, written): a registry slug or a .sqlite path.
    #[arg(long)]
    pub to: String,

    /// Print the plan without writing to the destination.
    #[arg(long)]
    pub dry_run: bool,

    /// Skip copying the (large) imagedata thumbnail BLOBs (copied by default).
    #[arg(long)]
    pub no_image_data: bool,

    /// Restrict the pull to projects whose name matches (substring);
    /// cascades to their targets, plans, and images.
    #[arg(short, long)]
    pub project: Option<String>,

    /// Path to the database registry JSON file (only consulted when
    /// --from/--to is a slug; defaults to the platform config directory).
    #[arg(long)]
    pub registry: Option<String>,

    /// Verbose: print a per-entity trace of inserts/updates.
    #[arg(short, long)]
    pub verbose: bool,
}

/// The options of `psf-guard sync planning`.
#[derive(clap::Args)]
pub struct SyncPlanningArgs {
    /// Local database (source, read-only): a registry slug or a .sqlite path.
    #[arg(long)]
    pub from: String,

    /// Telescope database (destination, written): a registry slug or a .sqlite path.
    #[arg(long)]
    pub to: String,

    /// Print the plan without writing to the destination.
    #[arg(long)]
    pub dry_run: bool,

    /// Restrict the push to projects whose name matches (substring).
    #[arg(short, long)]
    pub project: Option<String>,

    /// Path to the database registry JSON file (only consulted when
    /// --from/--to is a slug; defaults to the platform config directory).
    #[arg(long)]
    pub registry: Option<String>,

    /// Verbose: print a per-entity trace of inserts/updates.
    #[arg(short, long)]
    pub verbose: bool,
}
