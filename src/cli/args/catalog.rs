//! Arguments of the catalog commands: export, import, creating a database,
//! merging copies, listing grades and regrading.

use super::*;
use psf_stacking::ids::{ProjectId, TargetId};
use std::path::PathBuf;

/// CLI spelling of [`psf_stacking::hosted::ExportLayout`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum ExportLayoutArg {
    /// Grouped by target, PSF Guard's own tree.
    #[default]
    Standard,
    /// One root per frame type, for WeightedBatchPreprocessing.
    Wbpp,
}

impl From<ExportLayoutArg> for psf_stacking::hosted::ExportLayout {
    fn from(value: ExportLayoutArg) -> Self {
        match value {
            ExportLayoutArg::Standard => Self::Standard,
            ExportLayoutArg::Wbpp => Self::Wbpp,
        }
    }
}

/// CLI spelling of [`psf_guard_import::commands::export::Placement`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum ExportPlacementArg {
    /// Copy every frame.
    #[default]
    Copy,
    /// Hardlink on the same filesystem, falling back to copy.
    Hardlink,
    /// Copy-on-write clone where the filesystem can, falling back to copy.
    Reflink,
    /// Symbolic links to the originals, which may sit on a network mount.
    Symlink,
    /// Place nothing: the WBPP runner points to the originals where they are.
    Reference,
}

impl From<ExportPlacementArg> for psf_guard_import::commands::export::Placement {
    fn from(value: ExportPlacementArg) -> Self {
        match value {
            ExportPlacementArg::Copy => Self::Copy,
            ExportPlacementArg::Hardlink => Self::Hardlink,
            ExportPlacementArg::Reflink => Self::Reflink,
            ExportPlacementArg::Symlink => Self::Symlink,
            ExportPlacementArg::Reference => Self::Reference,
        }
    }
}

/// Mirror of [`psf_guard_import::astrobin::AstroBinDetail`] for the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AstroBinDetailArg {
    /// Date, filter, number and duration.
    Essentials,
    /// Every column the catalog and the frames' headers can fill.
    Full,
}

impl From<AstroBinDetailArg> for psf_guard_import::astrobin::AstroBinDetail {
    fn from(value: AstroBinDetailArg) -> Self {
        match value {
            AstroBinDetailArg::Essentials => Self::Essentials,
            AstroBinDetailArg::Full => Self::Full,
        }
    }
}

/// Mirrors of the WBPP option enums for the command line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum WbppQualityArg {
    #[default]
    Maximum,
    Good,
    Fast,
}

impl From<WbppQualityArg> for psf_guard_core::wbpp_options::WbppQuality {
    fn from(value: WbppQualityArg) -> Self {
        match value {
            WbppQualityArg::Maximum => Self::Maximum,
            WbppQualityArg::Good => Self::Good,
            WbppQualityArg::Fast => Self::Fast,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum WbppFastIntegrationArg {
    #[default]
    Off,
    Auto,
    On,
}

impl From<WbppFastIntegrationArg> for psf_guard_core::wbpp_options::WbppFastIntegration {
    fn from(value: WbppFastIntegrationArg) -> Self {
        match value {
            WbppFastIntegrationArg::Off => Self::Off,
            WbppFastIntegrationArg::Auto => Self::Auto,
            WbppFastIntegrationArg::On => Self::On,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum WbppDrizzleArg {
    #[default]
    Off,
    #[value(name = "2x")]
    Scale2,
    #[value(name = "3x")]
    Scale3,
}

impl From<WbppDrizzleArg> for psf_guard_core::wbpp_options::WbppDrizzle {
    fn from(value: WbppDrizzleArg) -> Self {
        match value {
            WbppDrizzleArg::Off => Self::Off,
            WbppDrizzleArg::Scale2 => Self::Scale2,
            WbppDrizzleArg::Scale3 => Self::Scale3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum WbppRejectionArg {
    PercentileClip,
    WinsorizedSigma,
    LinearFit,
    Esd,
    Rcr,
    Auto,
}

impl From<WbppRejectionArg> for psf_guard_core::wbpp_options::WbppRejection {
    fn from(value: WbppRejectionArg) -> Self {
        match value {
            WbppRejectionArg::PercentileClip => Self::PercentileClip,
            WbppRejectionArg::WinsorizedSigma => Self::WinsorizedSigma,
            WbppRejectionArg::LinearFit => Self::LinearFit,
            WbppRejectionArg::Esd => Self::Esd,
            WbppRejectionArg::Rcr => Self::Rcr,
            WbppRejectionArg::Auto => Self::Auto,
        }
    }
}

/// The WBPP settings an export's runner passes, shared by `export` and
/// `stack-wbpp`.
#[derive(Debug, Clone, clap::Args)]
pub struct WbppOptionArgs {
    /// How hard WBPP works at local normalization: WBPP's own presets.
    #[arg(long, value_enum, default_value_t = WbppQualityArg::Maximum)]
    pub wbpp_quality: WbppQualityArg,

    /// Fast Integration of the light groups. WBPP switches any group of
    /// 150 frames or more to it on its own unless told `off`.
    #[arg(long, value_enum, default_value_t = WbppFastIntegrationArg::Off)]
    pub wbpp_fast_integration: WbppFastIntegrationArg,

    /// Drizzle integration of the lights, at WBPP's default drop shrink.
    #[arg(long, value_enum, default_value_t = WbppDrizzleArg::Off)]
    pub wbpp_drizzle: WbppDrizzleArg,

    /// Crop the masters to the area every frame covers (WBPP's default is on).
    #[arg(long)]
    pub wbpp_autocrop: Option<bool>,

    /// The light integration's pixel rejection (WBPP's default is auto).
    #[arg(long, value_enum)]
    pub wbpp_rejection: Option<WbppRejectionArg>,
}

impl From<&WbppOptionArgs> for psf_guard_core::wbpp_options::WbppOptions {
    fn from(args: &WbppOptionArgs) -> Self {
        Self {
            quality: args.wbpp_quality.into(),
            fast_integration: args.wbpp_fast_integration.into(),
            drizzle: args.wbpp_drizzle.into(),
            autocrop: args.wbpp_autocrop,
            rejection: args.wbpp_rejection.map(Into::into),
        }
    }
}

/// The options of `psf-guard astrobin-csv`.
#[derive(clap::Args)]
pub struct AstrobinCsvArgs {
    /// Registry slug or path of the database.
    pub db: String,

    /// Export one target by id.
    #[arg(long, conflicts_with = "project_id")]
    pub target_id: Option<TargetId>,

    /// Export a whole project by id.
    #[arg(long)]
    pub project_id: Option<ProjectId>,

    /// Count ungraded (Pending) lights too. Rejects never count.
    #[arg(long)]
    pub include_pending: bool,

    /// How much of the CSV to fill in.
    #[arg(long, value_enum, default_value_t = AstroBinDetailArg::Essentials)]
    pub detail: AstroBinDetailArg,

    /// A filter name and its AstroBin id, as `NAME=ID`. Repeatable;
    /// adds to (and overrides) the registry's AstroBin settings.
    #[arg(long = "filter-id", value_name = "NAME=ID")]
    pub filter_ids: Vec<String>,

    /// Write the CSV here instead of standard output.
    #[arg(short, long)]
    pub output: Option<String>,

    /// Override the image directories to search for `--detail full`
    /// (defaults to the registry entry's).
    #[arg(long, value_delimiter = ',')]
    pub image_dirs: Option<Vec<String>>,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory).
    #[arg(long)]
    pub registry: Option<String>,
}

/// The options of `psf-guard export`.
#[derive(clap::Args)]
pub struct ExportArgs {
    /// Registry slug or path of the database.
    pub db: String,

    /// Destination folder for the export tree.
    #[arg(long)]
    pub dest: String,

    /// Also export ungraded (Pending) frames.
    #[arg(long)]
    pub include_pending: bool,

    /// Leave calibration frames out and export the lights alone, for
    /// calibrating with your own masters.
    #[arg(long)]
    pub no_calibration: bool,

    /// Filter by project name (substring match).
    #[arg(short, long)]
    pub project: Option<String>,

    /// Filter by target name (substring match).
    #[arg(short, long)]
    pub target: Option<String>,

    /// Restrict to one filter name (exact, case-insensitive).
    #[arg(long)]
    pub filter: Option<String>,

    /// How to arrange the tree. `standard` groups by target;
    /// `wbpp` gives each frame type its own root for
    /// WeightedBatchPreprocessing and folds dark flats in with the darks.
    #[arg(long, value_enum, default_value_t = ExportLayoutArg::Standard)]
    pub layout: ExportLayoutArg,

    /// Hardlink instead of copy (instant + no extra disk when the
    /// destination is on the same filesystem; falls back to copy).
    /// The same as `--placement hardlink`.
    #[arg(long)]
    pub link: bool,

    /// How the frames land. `symlink` points the tree at the originals,
    /// which may be on a network mount; `reference` places nothing and
    /// writes a WBPP runner that points to them where they are.
    #[arg(long, value_enum, default_value_t = ExportPlacementArg::Copy)]
    pub placement: ExportPlacementArg,

    /// For `--placement reference`: the folder the runner finds frames
    /// below, as this machine sees it. Defaults to the frames' common
    /// parent.
    #[arg(long)]
    pub local_root: Option<String>,

    /// For `--placement reference`: that same folder as the machine
    /// running PixInsight sees it, when that is another machine (a
    /// drive letter or share for this machine's mount).
    #[arg(long)]
    pub remote_root: Option<String>,

    /// Print the plan without writing anything.
    #[arg(long)]
    pub dry_run: bool,

    #[command(flatten)]
    pub wbpp: WbppOptionArgs,

    /// Override the image directories to search (defaults to the
    /// registry entry's; required when `db` is a bare .sqlite path).
    #[arg(long, value_delimiter = ',')]
    pub image_dirs: Option<Vec<String>>,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory).
    #[arg(long)]
    pub registry: Option<String>,
}

/// The options of `psf-guard create-db`.
#[derive(clap::Args)]
pub struct CreateDbArgs {
    /// Path of the new .sqlite database file to create.
    pub database: String,

    /// Directories (or single FITS or XISF files) to import.
    #[arg(required = true)]
    pub directories: Vec<String>,

    /// Display name for the registry entry (defaults to the DB filename).
    #[arg(long)]
    pub name: Option<String>,

    /// Time gap (days) between frames of the same rig that starts a new
    /// project.
    #[arg(long, default_value_t = psf_guard_import::commands::import::grouping::DEFAULT_TIME_GAP_DAYS)]
    pub time_gap_days: f64,

    /// Profile ID to attach imported rows to (defaults to a fresh one).
    #[arg(long)]
    pub profile_id: Option<String>,

    /// Preview the plan; the database file is still created but the
    /// import transaction is rolled back.
    #[arg(long)]
    pub dry_run: bool,

    /// Do not register the new database in the shared registry.
    #[arg(long)]
    pub no_register: bool,

    /// Leave out files and folders matching this pattern, relative to
    /// each directory, such as `**/Hocus Focus/**`. Repeat for more.
    /// A folder holding a `.psfguardignore` file is always skipped.
    #[arg(long = "exclude", value_name = "PATTERN")]
    pub exclude: Vec<String>,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory). Useful for dev/test isolation.
    #[arg(long)]
    pub registry: Option<String>,
}

/// The options of `psf-guard import`.
#[derive(clap::Args)]
pub struct ImportArgs {
    /// Registry slug or path of the target database.
    pub db: String,

    /// Directories (or single FITS or XISF files) to import.
    #[arg(required = true)]
    pub directories: Vec<String>,

    /// Time gap (days) between frames of the same rig that starts a new
    /// project.
    #[arg(long, default_value_t = psf_guard_import::commands::import::grouping::DEFAULT_TIME_GAP_DAYS)]
    pub time_gap_days: f64,

    /// Profile ID to attach imported rows to (defaults to the database's
    /// single profile; required if it has several).
    #[arg(long)]
    pub profile_id: Option<String>,

    /// Preview the plan and roll back without writing.
    #[arg(long)]
    pub dry_run: bool,

    /// Do NOT attach frames to existing targets — synthesize new
    /// structure for everything (ground-zero import).
    #[arg(long)]
    pub no_attach: bool,

    /// Coordinate-match radius (degrees) for attaching to an existing
    /// target.
    #[arg(long, default_value_t = psf_guard_import::commands::import::DEFAULT_MATCH_RADIUS_DEG)]
    pub match_radius_deg: f64,

    /// Import only light frames; calibration files are counted and
    /// left alone.
    #[arg(long, conflicts_with = "calibration_only")]
    pub lights_only: bool,

    /// Import only calibration frames; lights are counted and left
    /// alone.
    #[arg(long)]
    pub calibration_only: bool,

    /// Leave processing artifacts (integration masters, PixInsight
    /// calibrated/registered intermediates) out of the catalog.
    #[arg(long)]
    pub skip_processed: bool,

    /// Catalog calibrated and registered copies (WBPP, Siril, ASTAP,
    /// DeepSkyStacker output) as lights of their own instead of pairing
    /// them with the light they were made from.
    #[arg(long)]
    pub no_pairing: bool,

    /// Take lights from a rig this catalog has not recorded. Off by
    /// default: such frames are listed and left out, since a stranger's
    /// frame in this catalog's folders is usually a filing mistake.
    #[arg(long)]
    pub accept_other_rigs: bool,

    /// Leave out files and folders matching this pattern, relative to
    /// each directory, such as `**/Hocus Focus/**`. Repeat for more.
    /// Adds to the scan rules of a registered database. A folder
    /// holding a `.psfguardignore` file is always skipped.
    #[arg(long = "exclude", value_name = "PATTERN")]
    pub exclude: Vec<String>,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory).
    #[arg(long)]
    pub registry: Option<String>,

    /// Where the server keeps stacks (its `--stack-dir`). WBPP master
    /// lights the import finds become WBPP stacks there. Without this or
    /// `--cache-dir`, the import uses the folder chosen in Settings, or
    /// the server's or the desktop app's default, whichever already holds
    /// this database's stacks.
    #[arg(long)]
    pub stack_dir: Option<String>,

    /// The server's cache folder (its `--cache-dir`), where stacks go
    /// unless a stack folder is set. See `--stack-dir`.
    #[arg(long)]
    pub cache_dir: Option<String>,
}

/// The options of `psf-guard merge-renamed-lights`.
#[derive(clap::Args)]
pub struct MergeRenamedLightsArgs {
    /// Slug of the database (from the registry) to operate on.
    #[arg(long)]
    pub db: String,

    /// Merge the pairs shown; without it nothing changes.
    #[arg(long)]
    pub apply: bool,

    /// The server's cache root (the `--cache-dir` the server runs
    /// with); the removed lights' cache files under it are deleted.
    #[arg(long, default_value = "./cache")]
    pub cache_dir: String,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory).
    #[arg(long)]
    pub registry: Option<String>,
}

/// The options of `psf-guard merge-imported-copies`.
#[derive(clap::Args)]
pub struct MergeImportedCopiesArgs {
    /// Slug of the database (from the registry) to operate on.
    #[arg(long)]
    pub db: String,

    /// Make the changes shown; without it nothing changes.
    #[arg(long)]
    pub apply: bool,

    /// The server's cache root (the `--cache-dir` the server runs
    /// with); the removed lights' cache files under it are deleted.
    #[arg(long, default_value = "./cache")]
    pub cache_dir: String,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory).
    #[arg(long)]
    pub registry: Option<String>,
}

/// The options of `psf-guard dump-grading`.
#[derive(clap::Args)]
pub struct DumpGradingArgs {
    /// Show only specific grading status (pending, accepted, rejected)
    #[arg(short, long)]
    pub status: Option<String>,

    /// Filter by project name
    #[arg(short, long)]
    pub project: Option<String>,

    /// Filter by target name
    #[arg(short, long)]
    pub target: Option<String>,

    /// Output format (json, csv, table)
    #[arg(short, long, default_value = "table")]
    pub format: String,
}

/// The options of `psf-guard regrade`.
#[derive(clap::Args)]
pub struct RegradeArgs {
    /// Database file to use
    pub database: String,

    /// Perform a dry run (show what would be changed without actually updating)
    #[arg(long)]
    pub dry_run: bool,

    /// Filter by target name
    #[arg(short, long)]
    pub target: Option<String>,

    /// Filter by project name
    #[arg(short, long)]
    pub project: Option<String>,

    /// Number of days to look back (default: 90)
    #[arg(long, default_value = "90")]
    pub days: u32,

    /// Reset mode: automatic, all, or none (default: none)
    #[arg(long, default_value = "none")]
    pub reset: String,

    #[command(flatten)]
    pub stat_options: StatisticalOptions,
}

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum QueryFormat {
    #[default]
    Table,
    Json,
    Csv,
}

#[derive(clap::Args)]
pub struct QueryArgs {
    /// Catalog file or registry slug.
    pub db: String,
    /// Return frames where this expression is true.
    pub expression: String,
    /// Limit the frames used to calculate medians and other statistics.
    #[arg(long, default_value = "")]
    pub scope: String,
    /// Comma-separated sort keys. Prefix a field with - to reverse it.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    pub sort: String,
    #[arg(long, value_enum, default_value_t)]
    pub format: QueryFormat,
    /// Print recorded file paths only, one per line.
    #[arg(long)]
    pub paths: bool,
    #[arg(long)]
    pub registry: Option<PathBuf>,
    /// The catalog's own cache folder, including the database slug.
    #[arg(long)]
    pub catalog_cache: Option<PathBuf>,
}
