use anyhow::Context;
use clap::{Parser, Subcommand, ValueEnum};
use std::time::Duration;

#[derive(Parser)]
#[command(name = "psf-guard")]
#[command(version)]
#[command(about = "PSF Guard: Astronomical image analysis and quality assessment tool", long_about = None)]
pub struct Cli {
    #[arg(short, long, default_value = "schedulerdb.sqlite")]
    pub database: String,

    #[command(subcommand)]
    pub command: Commands,
}

/// What `psf-guard noise-model` does.
#[derive(Subcommand, Debug)]
pub enum NoiseModelAction {
    /// Download ONNX Runtime and the latest noise model to this computer,
    /// and with `--sharpen-model` the latest sharpen model.
    Download {
        /// Leave out ONNX Runtime, such as when you installed one yourself
        /// and gave the worker its path.
        #[arg(long)]
        skip_runtime: bool,
        /// Leave out the noise model.
        #[arg(long)]
        skip_model: bool,
        /// Download the latest sharpen model too: about 1 GB.
        #[arg(long)]
        sharpen_model: bool,
        /// Download ONNX Runtime again when this release is installed
        /// already.
        #[arg(long)]
        force: bool,
    },
    /// Show what is installed on this computer and which models it runs.
    Status {
        /// The library of an ONNX Runtime you installed, or the folder
        /// that contains it, in place of the downloaded one.
        #[arg(long, value_name = "PATH")]
        onnxruntime: Option<String>,
    },
}

/// What `psf-guard rc-astro` does.
#[derive(Subcommand, Debug)]
pub enum RcAstroAction {
    /// Show RC-Astro's account and license state on this computer. This
    /// makes one online check with RC-Astro, as the account you run it as.
    ///
    /// Exits 0 when RC-Astro gave a report with no error, 77 when RC-Astro
    /// reported an error such as a refusal or no connection, and 1 when
    /// rc-astro could not be started, took too long or printed no report.
    License {
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        /// The rc-astro executable (defaults to PSF_GUARD_RC_ASTRO, then
        /// rc-astro on PATH, then the folder RC-Astro's installer uses).
        #[arg(long, value_name = "PATH")]
        rc_astro: Option<String>,
    },
}

/// What `psf-guard worker-service` does.
#[derive(Subcommand, Debug)]
pub enum WorkerServiceAction {
    /// Install the service, and start it.
    Install {
        /// The worker's settings file (defaults to the one the desktop app
        /// saves for this user).
        #[arg(long, value_name = "FILE")]
        config: Option<String>,
        /// The Windows account the service runs as, such as `PC\ann`.
        /// Defaults to the account running this command. The service gets
        /// that account's RC-Astro license and network shares.
        #[arg(long, value_name = "NAME", conflicts_with = "virtual_account")]
        account: Option<String>,
        /// Run as the service's own account, `NT SERVICE\PSFGuardWorker`,
        /// which needs no password but has no one's RC-Astro license or
        /// network shares.
        #[arg(long)]
        virtual_account: bool,
        /// Ask for the account's password even though the service already
        /// runs as it, such as after the password changed.
        #[arg(long, conflicts_with = "virtual_account")]
        new_password: bool,
        /// Read the account's password from one line of standard input.
        #[arg(long, conflicts_with = "virtual_account")]
        password_stdin: bool,
    },
    /// Stop and remove the service. Delete its copied executable, settings,
    /// task files and logs, the virtual account's profile, and the right to
    /// log on as a service when installing gave it.
    Uninstall,
    /// Run as the service. Windows starts this; it is not for a terminal.
    #[command(hide = true)]
    Run {
        #[arg(long, value_name = "FILE")]
        config: String,
    },
}

/// How a worker reaches task files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum WorkerFilesArg {
    /// Through the server.
    #[default]
    Remote,
    /// On storage shared with the server.
    Shared,
}

/// CLI spelling of [`crate::server::stack_preview::snr::StackFrameOrder`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum StackOrderArg {
    /// Chronological.
    #[default]
    Capture,
    /// Best frame first.
    Quality,
}

impl From<StackOrderArg> for crate::server::stack_preview::snr::StackFrameOrder {
    fn from(value: StackOrderArg) -> Self {
        match value {
            StackOrderArg::Capture => Self::Capture,
            StackOrderArg::Quality => Self::Quality,
        }
    }
}

/// CLI spelling of [`crate::commands::export::ExportLayout`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum ExportLayoutArg {
    /// Grouped by target, PSF Guard's own tree.
    #[default]
    Standard,
    /// One root per frame type, for WeightedBatchPreprocessing.
    Wbpp,
}

impl From<ExportLayoutArg> for crate::commands::export::ExportLayout {
    fn from(value: ExportLayoutArg) -> Self {
        match value {
            ExportLayoutArg::Standard => Self::Standard,
            ExportLayoutArg::Wbpp => Self::Wbpp,
        }
    }
}

/// CLI spelling of [`crate::commands::export::Placement`].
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

impl From<ExportPlacementArg> for crate::commands::export::Placement {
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

/// Mirror of [`crate::astrobin::AstroBinDetail`] for the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AstroBinDetailArg {
    /// Date, filter, number and duration.
    Essentials,
    /// Every column the catalog and the frames' headers can fill.
    Full,
}

impl From<AstroBinDetailArg> for crate::astrobin::AstroBinDetail {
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

impl From<WbppQualityArg> for crate::commands::export::wbpp::WbppQuality {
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

impl From<WbppFastIntegrationArg> for crate::commands::export::wbpp::WbppFastIntegration {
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

impl From<WbppDrizzleArg> for crate::commands::export::wbpp::WbppDrizzle {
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

impl From<WbppRejectionArg> for crate::commands::export::wbpp::WbppRejection {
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

impl From<&WbppOptionArgs> for crate::commands::export::wbpp::WbppOptions {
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

#[derive(Subcommand)]
pub enum Commands {
    /// Dump grading results for all images
    DumpGrading {
        /// Show only specific grading status (pending, accepted, rejected)
        #[arg(short, long)]
        status: Option<String>,

        /// Filter by project name
        #[arg(short, long)]
        project: Option<String>,

        /// Filter by target name
        #[arg(short, long)]
        target: Option<String>,

        /// Output format (json, csv, table)
        #[arg(short, long, default_value = "table")]
        format: String,
    },

    /// Create a new Target Scheduler database and import image folders into it.
    ///
    /// Bootstraps a fully-faithful scheduler database (vendored upstream
    /// schema, user_version 23) at the given path, then scans the supplied
    /// directories for light frames and synthesizes projects, targets,
    /// exposure templates and plans from their headers. Frames grade as
    /// Pending; quality backfill runs later (Scan Quality / screen-fits).
    /// Registers the new database in the shared registry unless
    /// `--no-register`.
    CreateDb(CreateDbArgs),

    /// Import image folders into an existing Target Scheduler database.
    ///
    /// Accepts a registry slug or a path to a .sqlite file. Frames whose
    /// basename is already recorded are skipped; remaining frames attach to
    /// EXISTING targets when the OBJECT name or coordinates match, and only
    /// unmatched frames create new projects/targets. Use --dry-run first to
    /// preview exactly what will happen.
    Import(ImportArgs),

    /// Remove everything a PSF Guard import created from a database.
    ///
    /// Deletes projects whose description carries the `Imported by PSF
    /// Guard` marker, together with their targets, exposure plans, rule
    /// weights, and acquired images. Frames that were ATTACHED to
    /// pre-existing projects are not touched. Recovery hatch for an import
    /// that should not have happened.
    RemoveImported {
        /// Registry slug or path of the database.
        db: String,

        /// Show what would be removed without writing.
        #[arg(long)]
        dry_run: bool,

        /// Path to the database registry JSON file (defaults to the platform
        /// config directory).
        #[arg(long)]
        registry: Option<String>,
    },

    /// Export ("take out") graded lights into a stacking-friendly folder.
    ///
    /// Selects non-rejected images (accepted only by default), locates the
    /// files under the database's image directories, and lays them out under
    /// <dest>. Re-runs skip files that already exist with the right size, so
    /// an export folder can be topped up after each session. Rejects are
    /// never exported.
    Export(ExportArgs),

    /// Write the acquisition CSV AstroBin imports for one target or project.
    ///
    /// One row per night, filter and exposure length. `essentials` (the
    /// default) is date, filter, number and duration; `full` adds binning,
    /// gain, sensor and ambient temperature, the f-number, and the
    /// calibration frames the library would match. AstroBin's `filter`
    /// column is its own numeric equipment id, taken from the registry's
    /// AstroBin settings or `--filter-id`.
    AstrobinCsv(AstrobinCsvArgs),

    /// List all projects
    ListProjects,

    /// List targets for a specific project
    ListTargets {
        /// Project ID or name
        project: String,
    },

    /// Move rejected files out of the directory tree PixInsight scans.
    ///
    /// Walks `gradingStatus = 2` images for the specified database (selected
    /// from the registry by slug), looks them up on disk under the DB's
    /// configured image_dirs, and moves each one — plus same-stem sidecars —
    /// to `<image_dir>/<P>/REJECT/<rest>` by default. Idempotent: re-runs
    /// skip rows already recorded in the `psf_guard_archive` sibling table.
    ///
    /// See `docs/design/reject-archive.md` for the safety model. Replaces
    /// `filter-rejected` for normal archive work.
    MoveRejects(MoveRejectsArgs),

    /// Move archived rejects back into the directory tree.
    ///
    /// Reverses `move-rejects`. By default restores only files that are no
    /// longer graded `Rejected` (i.e. you un-rejected them in the UI — to
    /// Accepted or Pending); use `--all` to restore everything in the
    /// archive. Never overwrites: if the original path is occupied, the file
    /// is restored beside it with a `.restored` suffix. On success the
    /// `psf_guard_archive` row is removed and emptied REJECT directories are
    /// pruned (a directory left holding only the manifest is kept).
    RestoreRejects(RestoreRejectsArgs),

    /// Take old rejected frames out of a database: their files go to a
    /// trash folder and a tombstone keeps what restore needs.
    ///
    /// Without `--apply` this only shows what would be removed and why any
    /// reject stays. Only frames rejected at least `--days` days ago
    /// qualify; frames in a collaboration report, and files another row
    /// also uses, stay. See `docs/design/reject-removal.md`.
    RemoveRejects(RemoveRejectsArgs),

    /// Merge lights cataloged twice because their file was renamed after
    /// it was imported: the first light, whose file is gone, takes the
    /// renamed file, and the second light is removed.
    ///
    /// Without `--apply` this only shows the pairs, and why any pair stays.
    /// `--apply` copies the database beside itself first. Close N.I.N.A. on
    /// that rig before applying.
    MergeRenamedLights(MergeRenamedLightsArgs),

    /// Remove lights an import cataloged beside Target Scheduler's records
    /// of the same files: the same file name, capture time, exposure, and
    /// filter, in another project or target. Target Scheduler's light stays
    /// and takes the copy's grade when it has none. Then delete the
    /// projects an import created that a merge left with no lights.
    ///
    /// Without `--apply` this only shows what would change, and why any
    /// light stays. `--apply` copies the database beside itself first.
    /// Close N.I.N.A. on that rig before applying.
    MergeImportedCopies(MergeImportedCopiesArgs),

    /// Put removed rejects back from the trash: a whole batch, or frames by
    /// GUID. Never overwrites; a taken name gets a `.restored` suffix.
    RestoreRemoved(RestoreRemovedArgs),

    /// List removal batches: when, how many frames, and whether their
    /// files are still in the trash.
    ListRemoved {
        /// Slug of the database (from the registry) to operate on.
        #[arg(long)]
        db: String,

        /// Path to the database registry JSON file.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Forget the saved rows of removals whose files the trash already
    /// deleted. A marker per frame stays, so Sync and imports still leave it
    /// out; it can never be restored.
    PurgeRemoved {
        /// Slug of the database (from the registry) to operate on.
        #[arg(long)]
        db: String,

        /// Only this removal batch; without it, every emptied one.
        #[arg(long)]
        batch: Option<String>,

        /// Path to the database registry JSON file.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Delete the trashed files of every removal past its retention. The
    /// tombstones stay; those frames can no longer be restored.
    EmptyRejectTrash {
        /// Slug of the database (from the registry) to operate on.
        #[arg(long)]
        db: String,

        /// Path to the database registry JSON file.
        #[arg(long)]
        registry: Option<String>,
    },

    FilterRejected(FilterRejectedArgs),

    /// Regrade images in the database based on statistical analysis
    Regrade {
        /// Database file to use
        database: String,

        /// Perform a dry run (show what would be changed without actually updating)
        #[arg(long)]
        dry_run: bool,

        /// Filter by target name
        #[arg(short, long)]
        target: Option<String>,

        /// Filter by project name
        #[arg(short, long)]
        project: Option<String>,

        /// Number of days to look back (default: 90)
        #[arg(long, default_value = "90")]
        days: u32,

        /// Reset mode: automatic, all, or none (default: none)
        #[arg(long, default_value = "none")]
        reset: String,

        #[command(flatten)]
        stat_options: StatisticalOptions,
    },

    /// Show details for specific images by ID
    ShowImages {
        /// Comma-separated list of image IDs
        ids: String,
    },

    /// Give Target Scheduler rows without a GUID a new one. Target
    /// Scheduler meant to do this when it added GUIDs (schema 22), but a
    /// database upgraded straight past 22 in one start was skipped. Copies
    /// the database beside itself first. Close N.I.N.A. on that rig before
    /// writing.
    FillGuids {
        /// Only report what is missing; write nothing
        #[arg(long)]
        dry_run: bool,
    },

    /// Manually update the grading status of an image
    UpdateGrade {
        /// Image ID to update
        id: i32,

        /// New grading status (pending, accepted, rejected)
        status: String,

        /// Rejection reason (optional, used when status is rejected)
        #[arg(short, long)]
        reason: Option<String>,
    },

    /// Read and display metadata from FITS files
    ReadFits {
        /// Path to FITS file or directory containing FITS files
        path: String,

        /// Show verbose output with all headers
        #[arg(short, long)]
        verbose: bool,

        /// Output format (table, json, csv)
        #[arg(short, long, default_value = "table")]
        format: String,
    },

    /// Analyze FITS images and compare computed statistics with database values
    AnalyzeFits(AnalyzeFitsArgs),

    /// Measure how the signal-to-noise ratio of a stack grows with depth.
    ///
    /// Integrates the frames one depth at a time and reads the accumulator on
    /// the way past, so the whole curve costs one stack rather than one stack
    /// per depth. Reports the fitted exponent against the −0.5 of perfect
    /// averaging, where the returns flattened, and what more frames would buy.
    /// Frames are stacked raw; calibration lives in the catalog.
    StackSnr {
        /// FITS or XISF files, or directories searched all the way down
        #[arg(required = true)]
        paths: Vec<String>,

        /// Integration order. `capture` is chronological and asks whether
        /// another night would help; `quality` puts the frames with the most
        /// and tightest stars first and asks which ones are worth keeping.
        #[arg(long, value_enum, default_value = "capture")]
        order: StackOrderArg,

        /// Write the curve and its reading here as JSON
        #[arg(long)]
        json: Option<std::path::PathBuf>,

        /// Write the curve here as CSV
        #[arg(long)]
        csv: Option<std::path::PathBuf>,

        /// Worker threads for the star detection a quality order needs
        #[arg(long)]
        threads: Option<usize>,

        /// Weight each frame by the inverse of its noise variance, relative
        /// to the first frame, instead of weighing every frame the same
        #[arg(long)]
        weight_by_noise: bool,
    },

    /// Screen FITS frames for occlusion, clouds, pointing and cached satellite risk
    ScreenFits(ScreenFitsArgs),

    /// Fetch a target's channel stacks from a PSF Guard server, register
    /// them and write them as a PSF-Studio tile store
    StudioSources(StudioSourcesArgs),

    /// Prepare a PSF-Studio tile store again from channel stacks that
    /// studio-sources downloaded, without the server
    StudioPrepare {
        /// The folder studio-sources downloaded the channel stacks to
        #[arg(long)]
        sources: String,

        /// Also write a document that starts as PSF Guard's default color
        /// flow to this path
        #[arg(long)]
        document: Option<String>,

        /// Prepare the store for this PSF-Studio document in place of the
        /// default flow: its processing tools run on each channel, and its
        /// background settings are used
        #[arg(long, conflicts_with = "document")]
        apply: Option<String>,

        /// Output path of the tile store
        #[arg(short, long)]
        output: String,
    },

    /// Register channel stacks from FITS or XISF files on this computer
    /// and write them as a PSF-Studio tile store. The files are read where
    /// they are and never changed
    StudioFiles(StudioFilesArgs),

    /// Prepare a picture's channel stacks and open them in PSF-Studio:
    /// from a PSF Guard server (--server, --db, --project, --target) or
    /// from stack files (--channel). A picture opened before keeps its
    /// document
    Studio(StudioArgs),

    /// Print the processing tools this computer can run, with their
    /// settings, as JSON
    StudioTools,

    /// Run one processing tool on an image PSF-Studio rendered, such as a
    /// layer or the picture at a Finish step, and write its result
    StudioTool {
        /// The image: a FITS file of one channel or three
        #[arg(long)]
        input: String,

        /// The tool, as JSON: {"provider": "nxt", "parameters": {...}}
        #[arg(long)]
        tool: String,

        /// Where the result is written, as a 32-bit FITS file
        #[arg(long)]
        output: String,

        /// Where the stars a star removal took out are written
        #[arg(long)]
        stars: Option<String>,

        /// The folder each run's result is kept in
        #[arg(long)]
        cache: String,

        /// Run the tool a second time on the image shifted by half a tile
        /// and average the two
        #[arg(long)]
        shifted: bool,
    },

    /// Write a PSF-Studio tile store from a FITS or XISF frame
    StudioStore {
        /// Path to the FITS or XISF frame
        input: String,

        /// Output path (if not provided, the frame's name with .pgtiles)
        #[arg(short, long)]
        output: Option<String>,

        /// Store 16-bit floats: half the size, about three significant
        /// digits. For display-referred images, not linear data
        #[arg(long)]
        half_floats: bool,
    },

    /// Convert FITS to PNG with MTF stretch applied
    StretchToPng {
        /// Path to FITS file
        fits_path: String,

        /// Output PNG path (if not provided, uses FITS filename with .png extension)
        #[arg(short, long)]
        output: Option<String>,

        /// MTF midtone balance factor (0.0-1.0, default: 0.2)
        #[arg(long, default_value = "0.2")]
        midtone_factor: f64,

        /// Shadow clipping in standard deviations (negative value, default: -2.8)
        #[arg(long, default_value = "-2.8")]
        shadow_clipping: f64,

        /// Apply logarithmic scaling instead of MTF stretch
        #[arg(long)]
        logarithmic: bool,

        /// Invert the image (black stars on white background)
        #[arg(long)]
        invert: bool,
    },

    /// Create annotated PNG with detected stars marked
    AnnotateStars {
        /// Path to FITS file
        fits_path: String,

        /// Output PNG path (if not provided, uses FITS filename with _annotated.png suffix)
        #[arg(short, long)]
        output: Option<String>,

        /// Maximum number of stars to annotate (default: 500)
        #[arg(long, default_value = "500")]
        max_stars: usize,

        /// Star detection algorithm to use: nina or hocusfocus
        #[arg(long, default_value = "hocusfocus")]
        detector: String,

        /// Star detection sensitivity (normal, high, highest) - only for nina detector
        #[arg(long, default_value = "normal")]
        sensitivity: String,

        /// MTF midtone balance factor (0.0-1.0, default: 0.2)
        #[arg(long, default_value = "0.2")]
        midtone_factor: f64,

        /// Shadow clipping in standard deviations (negative value, default: -2.8)
        #[arg(long, default_value = "-2.8")]
        shadow_clipping: f64,

        /// Color for star annotations (red, green, blue, yellow, cyan, magenta, white)
        #[arg(long, default_value = "red")]
        annotation_color: String,

        /// PSF fitting type (none, gaussian, moffat4)
        #[arg(long, default_value = "none")]
        psf_type: String,

        /// Enable verbose debug output
        #[arg(long, short)]
        verbose: bool,
    },

    /// Visualize PSF fit residuals for detected stars
    VisualizePsf(VisualizePsfArgs),

    /// Advanced multi-star PSF visualization with flexible layouts
    VisualizePsfMulti {
        /// Path to FITS file
        fits_path: String,

        /// Output PNG path
        #[arg(short, long)]
        output: Option<String>,

        /// Number of stars to visualize
        #[arg(long, default_value = "15")]
        num_stars: usize,

        /// PSF fitting type (gaussian or moffat4)
        #[arg(long, default_value = "moffat4")]
        psf_type: String,

        /// Sort criteria (r2, hfr, brightness)
        #[arg(long, default_value = "r2")]
        sort_by: String,

        /// Number of grid columns
        #[arg(long, default_value = "5")]
        grid_cols: usize,

        /// Star selection mode (top, regions, quality, corners)
        #[arg(long, default_value = "corners")]
        selection_mode: String,

        /// Enable verbose debug output
        #[arg(long, short)]
        verbose: bool,
    },

    /// Benchmark PSF fitting performance
    BenchmarkPsf {
        /// Path to FITS file
        fits_path: String,

        /// Number of runs for averaging (default: 5)
        #[arg(long, default_value = "5")]
        runs: usize,

        /// Enable verbose debug output
        #[arg(long, short)]
        verbose: bool,
    },

    /// Benchmark HocusFocus star detection over a frame manifest, recording
    /// star count, HFR, and wall time per frame — plus agreement with
    /// N.I.N.A.'s recorded values when the manifest carries them. Used to
    /// validate detector changes against real image corpora.
    BenchmarkDetection {
        /// JSON manifest: array of {path, telescope?, target?, filter?,
        /// grading_status?, nina_stars?, nina_hfr?}
        manifest: String,

        /// CSV output path
        #[arg(long, default_value = "benchmark-detection.csv")]
        output: String,

        /// Structure removal algorithm (filtered, atrous)
        #[arg(long, default_value = "filtered")]
        structure: String,

        /// Detection binning factor (1 = off)
        #[arg(long, default_value = "1")]
        binning: usize,

        /// Keep saturated stars detected and out of the HFR average
        #[arg(long)]
        keep_saturated: bool,

        /// PSF fitting type (none, gaussian, moffat4)
        #[arg(long, default_value = "none")]
        psf_type: String,

        /// Detection runs per frame; the median wall time is reported
        #[arg(long, default_value = "1")]
        runs: usize,

        /// Noise reduction radius override (default: detector default)
        #[arg(long)]
        noise_reduction: Option<usize>,

        /// Telescope-class preset: fixed (none), auto (classify each frame
        /// from its FOCALLEN/XPIXSZ headers), wide, standard, long
        #[arg(long, default_value = "fixed")]
        preset: String,

        /// Enable detector debug output
        #[arg(long, short)]
        verbose: bool,
    },

    /// Sync state between two Target Scheduler databases, matched by stable
    /// `guid` fields (TS plugin schema v22+). Three one-way operations: `sync
    /// pull` mirrors structure + captured images from a telescope DB into your
    /// local DB (preserving local grading), `sync planning` pushes planning
    /// settings back without changing telescope capture history, and `sync
    /// grades` pushes grading decisions back. Use the command for each direction
    /// instead of reversing one, which could overwrite work.
    Sync {
        #[command(subcommand)]
        kind: SyncKind,
    },

    /// Back up PSF Guard's settings and, unless `--scope meta`, every
    /// registered catalog into one zip archive in DESTINATION.
    ///
    /// Catalogs are copied with SQLite's online backup, a few pages at a
    /// time, so N.I.N.A. and a running server may keep writing. Peer keys,
    /// collaboration tokens and server tokens are left out unless
    /// `--include-secrets`. See docs/BACKUPS.md, which also explains how to
    /// restore by hand.
    Backup {
        /// Folder the archive goes to. Created if missing.
        destination: String,

        /// What to back up: `meta` for the settings alone, `full` for the
        /// settings and every catalog.
        #[arg(long, value_enum, default_value_t = crate::backup::BackupScope::Full)]
        scope: crate::backup::BackupScope,

        /// Keep peer keys, collaboration tokens and server tokens in the
        /// archive, in the clear.
        #[arg(long)]
        include_secrets: bool,

        /// Show what would be copied and where, without writing anything.
        #[arg(long)]
        dry_run: bool,

        /// The database registry (defaults to the platform config
        /// directory).
        #[arg(long)]
        registry: Option<String>,

        /// The server's TOML configuration file, to back it up too.
        #[arg(short, long)]
        config: Option<String>,

        /// Director's store, when the server keeps it somewhere other than
        /// beside the registry.
        #[arg(long)]
        director_meta: Option<String>,
    },

    /// Manage browser users for server mode.
    Users {
        #[command(subcommand)]
        action: UserCommand,
    },

    /// Maintain a database's calibration library.
    Calibration {
        #[command(subcommand)]
        action: CalibrationCommand,
    },

    /// N.I.N.A.'s offline sky maps for the Director framing view: download a
    /// whole-sky set from nighttime-imaging.eu, or point at one already on
    /// disk, and the framing view offers it as a survey layer with no network.
    SkyMaps {
        #[command(subcommand)]
        action: SkyMapsCommand,
    },

    /// Measure a catalog's flat groups on a copy: which nights' flats
    /// agree, where they changed, and how each light's flats are chosen.
    ///
    /// The catalog is opened read-only and copied into WORK; responses,
    /// comparisons and the report are written there. Frames are only read.
    FlatGroups {
        /// The catalog (.sqlite) to measure.
        catalog: String,

        /// Folder for the working copy, the response planes and the report.
        #[arg(long)]
        work: String,

        /// Image folders that hold the lights, for light evidence and
        /// `--lights`.
        #[arg(long = "images", value_name = "DIR")]
        images: Vec<String>,

        /// Rewrite calibration paths in the copy, as FROM=TO, when the
        /// catalog was made on another machine. Repeat for more.
        #[arg(long = "map-prefix", value_name = "FROM=TO")]
        map_prefix: Vec<String>,

        /// Write the report as JSON here.
        #[arg(long)]
        report: Option<String>,

        /// Also show how each light's flats are chosen (reads each light's
        /// header).
        #[arg(long)]
        lights: bool,

        /// Copy the catalog again even when WORK already contains a copy, and
        /// measure everything again.
        #[arg(long)]
        fresh: bool,
    },

    /// Run tasks for a PSF Guard server on this machine.
    ///
    /// Create a token in the server's Settings › Workers, then run
    /// `psf-guard worker --server http://host:3000`, with the token in
    /// PSF_GUARD_WORKER_TOKEN or `--token`. The worker offers the RC-Astro
    /// tools and the Seiza models installed here, runs the tasks the server
    /// sends it, and keeps running until you stop it with Ctrl-C.
    ///
    /// With `--config`, the worker reads its settings from a file instead,
    /// such as the one the desktop app writes. With `--tray`, the desktop
    /// app runs the worker in the menu bar or the system tray.
    Worker(WorkerArgs),

    /// Download Seiza's noise model, its sharpen model and ONNX Runtime to
    /// this computer, or show what is installed.
    ///
    /// The noise model is a noise reduction provider for stack processing,
    /// and the sharpen model a sharpening provider. Neither needs an
    /// RC-Astro license. PSF Guard never downloads them by itself: run
    /// `psf-guard noise-model download` on a worker computer, with
    /// `--sharpen-model` for the sharpen model, then restart the worker. A
    /// server downloads its own from Settings › Processing › Processing
    /// tools, or with this command on the server computer.
    NoiseModel {
        #[command(subcommand)]
        action: NoiseModelAction,
    },

    /// Check RC-Astro's tools on this computer.
    ///
    /// `psf-guard rc-astro license` shows which rc-astro PSF Guard found,
    /// the RC-Astro account this computer is registered to, and each
    /// product's license state. Run it on a worker computer as the account
    /// the worker runs under to see what the worker sees.
    RcAstro {
        #[command(subcommand)]
        action: RcAstroAction,
    },

    /// Run the worker as a Windows service, for a computer that runs work
    /// while nobody is logged in.
    ///
    /// Save the worker's settings in the desktop app's Settings ›
    /// Performance › Workers › Worker on this computer first, or write a
    /// settings file. Then, from a terminal opened as administrator, run
    /// `psf-guard-cli worker-service install`. The service starts with
    /// Windows and runs as the account that installed it, which needs a
    /// password.
    WorkerService {
        #[command(subcommand)]
        action: WorkerServiceAction,
    },

    /// Start the web server for API access and static file serving
    Server(ServerArgs),
}

/// The options of `psf-guard astrobin-csv`.
#[derive(clap::Args)]
pub struct AstrobinCsvArgs {
    /// Registry slug or path of the database.
    pub db: String,

    /// Export one target by id.
    #[arg(long, conflicts_with = "project_id")]
    pub target_id: Option<i32>,

    /// Export a whole project by id.
    #[arg(long)]
    pub project_id: Option<i32>,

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
    #[arg(long, default_value_t = crate::commands::import::grouping::DEFAULT_TIME_GAP_DAYS)]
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
    #[arg(long, default_value_t = crate::commands::import::grouping::DEFAULT_TIME_GAP_DAYS)]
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
    #[arg(long, default_value_t = crate::commands::import::DEFAULT_MATCH_RADIUS_DEG)]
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
}

/// The options of `psf-guard remove-rejects`.
#[derive(clap::Args)]
pub struct RemoveRejectsArgs {
    /// Slug of the database (from the registry) to operate on.
    #[arg(long)]
    pub db: String,

    /// Remove only frames rejected at least this many days ago.
    #[arg(long, default_value_t = crate::commands::reject_removal::DEFAULT_MIN_AGE_DAYS)]
    pub days: u32,

    /// Keep removed files in the trash this many days before
    /// `empty-reject-trash` may delete them.
    #[arg(long, default_value_t = crate::commands::reject_removal::DEFAULT_RETENTION_DAYS)]
    pub retention_days: u32,

    /// Only this project (by Id).
    #[arg(long)]
    pub project_id: Option<i64>,

    /// Only this target (by Id).
    #[arg(long)]
    pub target_id: Option<i64>,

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

/// The options of `psf-guard analyze-fits`.
#[derive(clap::Args)]
pub struct AnalyzeFitsArgs {
    /// Path to FITS file or directory containing FITS files
    pub path: String,

    /// Filter by project name
    #[arg(short, long)]
    pub project: Option<String>,

    /// Filter by target name
    #[arg(short, long)]
    pub target: Option<String>,

    /// Output format (table, json, csv)
    #[arg(short, long, default_value = "table")]
    pub format: String,

    /// Star detection algorithm to use (nina, hocusfocus)
    #[arg(long, default_value = "hocusfocus")]
    pub detector: String,

    /// Star detection sensitivity (normal, high, highest)
    #[arg(long, default_value = "normal")]
    pub sensitivity: String,

    /// Apply MTF stretch before detection (enabled by default, use --no-apply-stretch to disable)
    #[arg(long, default_value = "false")]
    pub apply_stretch: bool,

    /// Compare all detector combinations (overrides individual settings)
    #[arg(long)]
    pub compare_all: bool,

    /// PSF fitting type (none, gaussian, moffat4)
    #[arg(long, default_value = "none")]
    pub psf_type: String,

    /// Measure stars as the quality scan does, with the star detection
    /// below, and print one JSON line per frame beside the catalog row
    /// that has its file name. Reads the database read-only; folders
    /// are searched recursively.
    #[arg(long)]
    pub scan: bool,

    /// With --scan: auto, nina or hocus_focus
    #[arg(long, default_value = "auto")]
    pub scan_detector: String,

    /// With --scan: N.I.N.A.'s star sensitivity (normal, high, highest)
    #[arg(long, default_value = "high")]
    pub scan_sensitivity: String,

    /// With --scan: N.I.N.A.'s noise reduction (none, normal, high,
    /// highest, median)
    #[arg(long, default_value = "none")]
    pub scan_noise_reduction: String,

    /// With --scan: the Hocus Focus version (v3, v4)
    #[arg(long, default_value = "v4")]
    pub hocus_focus_version: String,

    /// With --scan: read the star detection block (profile records,
    /// rig and profile rows) from this registry file; the options above
    /// set its default row
    #[arg(long)]
    pub registry: Option<String>,

    /// Enable verbose debug output
    #[arg(long, short)]
    pub verbose: bool,
}

/// The options of `psf-guard screen-fits`.
#[derive(clap::Args)]
pub struct ScreenFitsArgs {
    /// Path to a FITS file or directory (searched recursively)
    pub path: String,

    /// Star detection algorithm to use (nina, hocusfocus)
    #[arg(long, default_value = "hocusfocus")]
    pub detector: String,

    /// Output format (table, csv, json)
    #[arg(short, long, default_value = "table")]
    pub format: String,

    /// Quality score below which a frame is rejected (0.0-1.0)
    #[arg(long, default_value = "0.35")]
    pub min_score: f64,

    /// Rise in dead-cell fraction over baseline that flags occlusion
    /// (0.0-1.0; lower = stricter). Clean-frame jitter is ~0.04.
    #[arg(long, default_value = "0.08")]
    pub dead_cell_rise: f64,

    /// Reject any frame whose measured HFR exceeds this value (pixels),
    /// like N.I.N.A. subframe selection. Off by default; 0 also means
    /// off.
    #[arg(long)]
    pub max_hfr: Option<f64>,

    /// Reject any frame with fewer detected stars than this. Off by
    /// default; 0 also means off.
    #[arg(long)]
    pub min_stars: Option<u32>,

    /// Ignore satellite-trail evidence: no score hit and no rejection
    /// from predicted or pixel-aligned trails (trails are easy to
    /// remove during stacking). The trail still shows as a warning.
    #[arg(long)]
    pub ignore_satellites: bool,

    /// Worker threads for frame analysis (default: all cores, bounded by
    /// available memory)
    #[arg(long)]
    pub threads: Option<usize>,

    /// Gap in minutes that splits an imaging session into sequences
    #[arg(long, default_value = "60")]
    pub session_gap: u64,

    /// Plate solve frames, add cached satellite risk, then write [Auto]
    /// rejections for supported quality/pointing findings into this
    /// scheduler DB (registry slug or path to a .sqlite file). Frames are
    /// matched by FITS filename and capture time. Isolated no-solves and
    /// operational failures are not rejected; already-rejected frames are
    /// left untouched.
    #[arg(long)]
    pub regrade_db: Option<String>,

    /// With --regrade-db: show what would change without writing
    #[arg(long, requires = "regrade_db")]
    pub dry_run: bool,

    /// Registry file for resolving --regrade-db slugs (defaults to the
    /// platform config location)
    #[arg(long)]
    pub registry: Option<String>,

    /// Cache root used by the server (for cached orbital elements and
    /// per-database satellite predictions)
    #[arg(long, default_value = "./cache")]
    pub cache_dir: String,

    /// Write annotated diagnostic PNGs for WARN/REJECT frames into this
    /// directory (grid overlay showing which cells drove the verdict)
    #[arg(long)]
    pub annotate: Option<String>,

    /// Enable verbose debug output
    #[arg(long, short)]
    pub verbose: bool,
}

/// The options of `psf-guard studio-sources`.
#[derive(clap::Args)]
pub struct StudioSourcesArgs {
    /// The server's address, such as http://localhost:3000
    #[arg(long)]
    pub server: String,

    /// The database's name in the server's URLs
    #[arg(long)]
    pub db: String,

    /// An API token, when the server requires one. Without it,
    /// PSF_GUARD_TOKEN is used, which PSF Studio sets. Prefer the
    /// variable: an argument is visible to every process on the
    /// machine.
    #[arg(long)]
    pub token: Option<String>,

    /// The project's ID
    #[arg(long)]
    pub project: i32,

    /// The target's ID
    #[arg(long)]
    pub target: i32,

    /// The channels to take, reference first, such as red,green,blue.
    /// Without this, every channel the target has
    #[arg(long, value_delimiter = ',')]
    pub channels: Vec<String>,

    /// Also write a document that starts as PSF Guard's default color
    /// flow to this path
    #[arg(long)]
    pub document: Option<String>,

    /// Prepare the store for this PSF-Studio document in place of the
    /// default flow: its processing tools run on each channel, and its
    /// background settings are used
    #[arg(long, conflicts_with = "document")]
    pub apply: Option<String>,

    /// Output path of the tile store
    #[arg(short, long)]
    pub output: String,
}

/// The options of `psf-guard studio-files`.
#[derive(clap::Args)]
pub struct StudioFilesArgs {
    /// One channel and its stack file, reference first, such as
    /// ha=Ha.xisf. Give the option once per channel. The channels are
    /// PSF Guard's: luminance, red, green, blue, ha, oiii, sii, nii
    #[arg(long = "channel", value_name = "CHANNEL=FILE", required = true)]
    pub channels: Vec<String>,

    /// Also write a document that starts as PSF Guard's default color
    /// flow to this path
    #[arg(long)]
    pub document: Option<String>,

    /// Prepare the store for this PSF-Studio document in place of the
    /// default flow
    #[arg(long, conflicts_with = "document")]
    pub apply: Option<String>,

    /// Where the first file points and its pixel scale, to plate solve
    /// it for color calibration: right ascension and declination in
    /// degrees, then arcseconds per pixel, such as 349.05,60.11,0.93.
    /// A stack often keeps neither in its header
    #[arg(long, value_name = "RA,DEC,SCALE")]
    pub pointing: Option<String>,

    /// Output path of the tile store
    #[arg(short, long)]
    pub output: String,
}

/// The options of `psf-guard studio`.
#[derive(clap::Args)]
pub struct StudioArgs {
    /// The server's address, such as http://localhost:3000
    #[arg(long, requires_all = ["db", "project", "target"], conflicts_with = "files")]
    pub server: Option<String>,

    /// The database's name in the server's URLs
    #[arg(long)]
    pub db: Option<String>,

    /// An API token, when the server requires one. Without it,
    /// PSF_GUARD_TOKEN is used, which PSF Studio sets.
    #[arg(long)]
    pub token: Option<String>,

    /// The project's ID
    #[arg(long)]
    pub project: Option<i32>,

    /// The target's ID
    #[arg(long)]
    pub target: Option<i32>,

    /// With --server: the channels to take, reference first. Without
    /// this, every channel the target has
    #[arg(long, value_delimiter = ',')]
    pub channels: Vec<String>,

    /// One channel and its FITS or XISF stack file, reference first,
    /// such as ha=Ha.xisf. Give the option once per channel
    #[arg(long = "channel", value_name = "CHANNEL=FILE")]
    pub files: Vec<String>,

    /// A FITS or XISF stack file whose channel is read from its FILTER
    /// header, or from its name when it has none. Give the option
    /// once per file. They follow the --channel files
    #[arg(long = "file", value_name = "FILE", conflicts_with = "server")]
    pub unnamed: Vec<String>,

    /// With --channel: where the first file points and its pixel
    /// scale, as RA,DEC,SCALE in degrees and arcseconds per pixel
    #[arg(long, value_name = "RA,DEC,SCALE")]
    pub pointing: Option<String>,

    /// The folder the picture's store and document are kept in
    #[arg(long)]
    pub folder: String,

    /// The picture's name: its store is NAME.pgtiles and its document
    /// NAME.json in the folder
    #[arg(long, default_value = "picture")]
    pub name: String,

    /// The PSF-Studio application or its executable. Without this,
    /// the PSF_STUDIO_APP environment variable
    #[arg(long)]
    pub app: Option<String>,

    /// Prepare the picture and do not open it
    #[arg(long)]
    pub no_open: bool,
}

/// The options of `psf-guard visualize-psf`.
#[derive(clap::Args)]
pub struct VisualizePsfArgs {
    /// Path to FITS file
    pub fits_path: String,

    /// Output PNG path (if not provided, uses FITS filename with _psf_residuals.png suffix)
    #[arg(short, long)]
    pub output: Option<String>,

    /// Star index to visualize (0-based, default: 0 for best star)
    #[arg(long)]
    pub star_index: Option<usize>,

    /// PSF fitting type (gaussian or moffat4)
    #[arg(long, default_value = "moffat4")]
    pub psf_type: String,

    /// Maximum number of stars to consider (default: 9)
    #[arg(long, default_value = "9")]
    pub max_stars: usize,

    /// Star selection mode (top, regions, quality, corners)
    #[arg(long, default_value = "top")]
    pub selection_mode: String,

    /// Sort criteria (r2, hfr, brightness)
    #[arg(long, default_value = "r2")]
    pub sort_by: String,

    /// Enable verbose debug output
    #[arg(long, short)]
    pub verbose: bool,
}

/// The options of `psf-guard worker`.
#[derive(clap::Args)]
pub struct WorkerArgs {
    /// The server's address, such as `http://192.168.1.10:3000`.
    /// Required unless the settings come from `--config` or `--tray`.
    #[arg(long, required_unless_present_any = ["config", "tray"])]
    pub server: Option<String>,

    /// Read the worker's settings from this file, such as the one the
    /// desktop app writes, instead of the other options.
    #[arg(
            long,
            value_name = "FILE",
            conflicts_with_all = ["server", "token", "name", "files", "maps", "work_dir", "rc_astro", "graxpert", "onnxruntime", "both_engines", "work", "slots"]
        )]
    pub config: Option<String>,

    /// Run in the menu bar (macOS) or the system tray (Windows), with
    /// the settings the desktop app saved, or those in `--config`.
    /// Desktop app builds only.
    #[arg(
            long,
            conflicts_with_all = ["server", "token", "name", "files", "maps", "work_dir", "rc_astro", "graxpert", "onnxruntime", "both_engines", "work", "slots"]
        )]
    pub tray: bool,

    /// The worker token from Settings › Workers. When omitted, the
    /// token is read from PSF_GUARD_WORKER_TOKEN, which keeps it out of
    /// the process list.
    #[arg(long)]
    pub token: Option<String>,

    /// The name Settings › Workers shows for this machine (defaults to
    /// its host name).
    #[arg(long)]
    pub name: Option<String>,

    /// How task files reach this machine: `remote` sends every file
    /// through the server; `shared` reads and writes them on storage
    /// this machine shares with the server, and sends a file through
    /// the server only when it cannot see it.
    #[arg(long, value_enum, default_value_t = WorkerFilesArg::Remote)]
    pub files: WorkerFilesArg,

    /// Where a server folder is on this machine, as SERVER=LOCAL, for
    /// shared files. Repeat for more folders. Implies `--files shared`.
    /// Without a map, shared mode reads the server's paths as they are.
    #[arg(long = "map", value_name = "SERVER=LOCAL")]
    pub maps: Vec<String>,

    /// Folder for downloaded inputs and for outputs before they are
    /// uploaded (defaults to the system temporary folder).
    #[arg(long)]
    pub work_dir: Option<String>,

    /// The rc-astro executable (defaults to PSF_GUARD_RC_ASTRO, then
    /// rc-astro on PATH, then the folder RC-Astro's installer uses).
    #[arg(long)]
    pub rc_astro: Option<String>,

    /// The GraXpert program, for background extraction (defaults to
    /// PSF_GUARD_GRAXPERT, then GraXpert on PATH, then the folder
    /// GraXpert's installer uses). GraXpert must have downloaded its
    /// background model: the worker never downloads it.
    #[arg(long, value_name = "PATH")]
    pub graxpert: Option<String>,

    /// The library of an ONNX Runtime you installed for the noise
    /// model and the sharpen model, or the folder that contains it
    /// (defaults to the one `psf-guard noise-model download` fetched).
    #[arg(long, value_name = "PATH")]
    pub onnxruntime: Option<String>,

    /// Run the noise model and the sharpen model on Apple's GPU and
    /// Neural Engine at once, which is faster. It has an effect only
    /// on a Mac with Apple silicon. Bright star cores can differ by
    /// about 1% from a run on the GPU alone.
    #[arg(long)]
    pub both_engines: bool,

    /// Work this worker accepts: `stack` for stack builds, `processing`
    /// (or `rc-astro`) for every processing step, or `noise-model`,
    /// `sharpen-model`, `bxt`, `nxt` or `sxt` for one provider. Repeat
    /// for more. Without this option, the worker accepts every task type
    /// it can run. Choose where tasks run in Settings › Workers.
    /// Restart the worker after licensing or upgrading rc-astro.
    #[arg(long = "work", value_name = "WORK")]
    pub work: Vec<String>,

    /// How many tasks this worker runs at once, from 1 to 16. Each
    /// RC-Astro step uses the GPU, so more than one seldom helps.
    #[arg(long, default_value_t = 1)]
    pub slots: usize,
}

/// The options of `psf-guard server`.
#[derive(clap::Args)]
pub struct ServerArgs {
    /// Path to TOML configuration file
    #[arg(short, long)]
    pub config: Option<String>,

    /// Path to the database registry JSON file (defaults to the platform
    /// config directory; useful for dev/test isolation).
    #[arg(long)]
    pub registry: Option<String>,

    /// Database file to use. Registered into the registry on first run
    /// so subsequent starts pick it up automatically.
    pub database: Option<String>,

    /// Base directories containing the image files. Used as the new
    /// database's image directories when registering for the first time.
    pub image_dirs: Vec<String>,

    /// Directory to serve static files from (for React app, optional - uses embedded files if not provided)
    #[arg(long)]
    pub static_dir: Option<String>,

    /// Cache directory for processed images (overrides config file)
    #[arg(long)]
    pub cache_dir: Option<String>,

    /// Where stacks go (overrides config file; defaults to Settings,
    /// else the cache directory)
    #[arg(long)]
    pub stack_dir: Option<String>,

    /// Where calibration masters go (overrides config file; defaults to
    /// Settings, else the cache directory)
    #[arg(long)]
    pub calibration_dir: Option<String>,

    /// Port to listen on (overrides config file)
    #[arg(short, long)]
    pub port: Option<u16>,

    /// Host to bind to (overrides config file; defaults to 0.0.0.0)
    #[arg(long)]
    pub host: Option<String>,

    /// Enable background pre-generation of screen-sized preview images
    #[arg(long)]
    pub pregenerate_screen: bool,

    /// Enable background pre-generation of large preview images (2000px max)
    #[arg(long)]
    pub pregenerate_large: bool,

    /// Enable background pre-generation of original-sized preview images
    #[arg(long)]
    pub pregenerate_original: bool,

    /// Enable background pre-generation of star-annotated images
    #[arg(long)]
    pub pregenerate_annotated: bool,

    /// Enable all image pre-generation types (equivalent to all --pregenerate-* flags)
    #[arg(long)]
    pub pregenerate_all: bool,

    /// Cache expiration time for pre-generated images (default: 1y)
    #[arg(long, default_value = "1y")]
    pub cache_expiry: String,

    /// Allow HTTP clients to add/edit/remove databases via the
    /// `/api/databases` endpoints. Off by default because the same UI
    /// could let any reachable client mutate the user's configured DB list
    /// and image directories. Enable only when the server is bound to a
    /// trusted interface (e.g. localhost). Tauri mode always enables it.
    #[arg(long)]
    pub allow_database_management: bool,

    /// Keep the planning store at this separate SQLite path instead of
    /// the default file beside the registry. Requires
    /// --allow-database-management. Creates a new store only if the path
    /// does not exist; never adopts a catalog or arbitrary database.
    #[arg(long, requires = "allow_database_management")]
    pub director_meta: Option<std::path::PathBuf>,

    /// Serve a network address with no user accounts, granting every
    /// caller the access a localhost server grants. Off by default: a
    /// server bound anywhere but loopback returns HTTP 401 until an
    /// operator adds a user. Use this only on a network you trust as much
    /// as the machine itself. Adding accounts is the better fix — see
    /// `psf-guard users add`.
    #[arg(long)]
    pub allow_anonymous_access: bool,
}

#[derive(Subcommand)]
pub enum CalibrationCommand {
    /// Merge calibration rows that record one exposure more than once: a
    /// copy left behind by a filer, or a second copy in another scanned
    /// folder. The oldest row of each exposure stays and moves to a live
    /// copy when its own file is gone; masters built from a merged row are
    /// built again. Files are never moved or deleted.
    RepairDuplicates {
        /// The scheduler database.
        db: String,

        /// Report what would change without writing.
        #[arg(long)]
        dry_run: bool,

        /// Read recorded paths under FROM at TO instead, for a dry run
        /// against a catalog copied from another machine
        /// (`/mnt/share=/Volumes/share`).
        #[arg(long, value_name = "FROM=TO", requires = "dry_run")]
        map_prefix: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum SkyMapsCommand {
    /// Download a set, check it, and install it in the offline sky maps
    /// folder, as Settings › Offline sky maps does. `full` is the whole-sky
    /// DSS set (3.3 GB), `nsns-ohs` is the Northern Sky Narrowband Survey in
    /// SHO color (1.4 GB), and `nsns-ohs-starless` is its starless version
    /// (0.5 GB). A published set is checked against its recorded size and
    /// SHA-256; any other value is read as a zip URL and is not checked.
    Install {
        /// `full`, `nsns-ohs`, `nsns-ohs-starless`, or a URL to a zip.
        source: String,

        /// The offline sky maps folder. Without it: PSF_GUARD_SKY_MAPS_DIR,
        /// else `sky-maps` in PSF Guard's data folder. Give the folder
        /// chosen in Settings when one is set there.
        #[arg(long, value_name = "DIR")]
        dir: Option<String>,
    },

    /// List the installed sets: those in the offline sky maps folder, and
    /// any left under a server's cache folder by an earlier version.
    List {
        /// The offline sky maps folder, as for `install`.
        #[arg(long, value_name = "DIR")]
        dir: Option<String>,

        /// The server's cache root (the `--cache-dir` the server runs with).
        #[arg(long, default_value = "./cache")]
        cache_dir: String,
    },
}

#[derive(Subcommand)]
pub enum UserCommand {
    /// List configured browser users.
    List {
        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Add a browser user.
    Add {
        /// Login name.
        username: String,

        /// Access granted to the user.
        #[arg(long, value_enum)]
        role: UserRoleArg,

        /// Optional contact email.
        #[arg(long)]
        email: Option<String>,

        /// Read the password from this file. If omitted, prompt twice.
        #[arg(long)]
        password_file: Option<String>,

        /// Replace an existing user with the same name.
        #[arg(long)]
        replace: bool,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Manage personal API tokens for scripts and MCP clients.
    Token {
        #[command(subcommand)]
        action: TokenCommand,
    },

    /// Remove a browser user.
    Remove {
        /// Login name.
        username: String,

        /// Permit removal of the last user. This disables browser
        /// authentication after restart.
        #[arg(long)]
        allow_empty: bool,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },
}

#[derive(Debug, Clone, Subcommand)]
pub enum TokenCommand {
    /// List tokens. The secret is never shown again.
    List {
        /// Show one user's tokens.
        #[arg(long)]
        user: Option<String>,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Mint a token for a user and print it once.
    Create {
        /// The user the token acts as.
        username: String,

        /// What the token is for, such as "claude on laptop".
        #[arg(long)]
        label: String,

        /// Grant read access only, whatever the user's role.
        #[arg(long)]
        read_only: bool,

        /// Expire after this many days. Omit for no expiry.
        #[arg(long)]
        expires_days: Option<u32>,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },

    /// Revoke a token by id.
    Revoke {
        /// The token id from `users token list`.
        id: String,

        /// Path to the database registry JSON file. The auth registry sits
        /// beside it. Defaults to the platform config directory.
        #[arg(long)]
        registry: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum UserRoleArg {
    ReadOnly,
    ReadWrite,
}

impl From<UserRoleArg> for crate::auth_registry::AccessRole {
    fn from(value: UserRoleArg) -> Self {
        match value {
            UserRoleArg::ReadOnly => Self::ReadOnly,
            UserRoleArg::ReadWrite => Self::ReadWrite,
        }
    }
}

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

#[derive(Parser, Debug, Clone)]
pub struct StatisticalOptions {
    /// Enable statistical analysis
    #[arg(long)]
    pub enable_statistical: bool,

    /// Enable HFR outlier detection
    #[arg(long, requires = "enable_statistical")]
    pub stat_hfr: bool,

    /// Standard deviations for HFR outlier detection
    #[arg(long, default_value = "2.0", requires = "stat_hfr")]
    pub hfr_stddev: f64,

    /// Enable star count outlier detection
    #[arg(long, requires = "enable_statistical")]
    pub stat_stars: bool,

    /// Standard deviations for star count outlier detection
    #[arg(long, default_value = "2.0", requires = "stat_stars")]
    pub star_stddev: f64,

    /// Enable distribution analysis (median/mean shift detection)
    #[arg(long, requires = "enable_statistical")]
    pub stat_distribution: bool,

    /// Percentage threshold for median shift from mean (0.0-1.0)
    #[arg(long, default_value = "0.1", requires = "stat_distribution")]
    pub median_shift_threshold: f64,

    /// Enable cloud detection (sudden rises in median HFR or drops in star count)
    #[arg(long, requires = "enable_statistical")]
    pub stat_clouds: bool,

    /// Percentage threshold for cloud detection (0.0-1.0, e.g. 0.2 = 20% change)
    #[arg(long, default_value = "0.2", requires = "stat_clouds")]
    pub cloud_threshold: f64,

    /// Number of images needed to establish baseline after cloud event
    #[arg(long, default_value = "5", requires = "stat_clouds")]
    pub cloud_baseline_count: usize,
}

impl StatisticalOptions {
    pub fn to_grading_config(&self) -> Option<crate::grading::StatisticalGradingConfig> {
        if self.enable_statistical {
            Some(crate::grading::StatisticalGradingConfig {
                enable_hfr_analysis: self.stat_hfr,
                hfr_stddev_threshold: self.hfr_stddev,
                enable_star_count_analysis: self.stat_stars,
                star_count_stddev_threshold: self.star_stddev,
                enable_distribution_analysis: self.stat_distribution,
                median_shift_threshold: self.median_shift_threshold,
                enable_cloud_detection: self.stat_clouds,
                cloud_threshold: self.cloud_threshold,
                cloud_baseline_count: self.cloud_baseline_count,
            })
        } else {
            None
        }
    }
}

/// Configuration for background image pre-generation
#[derive(Debug, Clone)]
pub struct PregenerationConfig {
    pub screen_enabled: bool,
    pub large_enabled: bool,
    pub original_enabled: bool,
    pub annotated_enabled: bool,
    pub cache_expiry: Duration,
}

impl Default for PregenerationConfig {
    fn default() -> Self {
        Self {
            screen_enabled: false,
            large_enabled: false,
            original_enabled: false,
            annotated_enabled: false,
            cache_expiry: Duration::from_secs(86400 * 365), // 1 year default
        }
    }
}

impl PregenerationConfig {
    /// Create configuration from server command arguments
    pub fn from_server_args(
        pregenerate_screen: bool,
        pregenerate_large: bool,
        pregenerate_original: bool,
        pregenerate_annotated: bool,
        pregenerate_all: bool,
        cache_expiry_str: &str,
    ) -> anyhow::Result<Self> {
        // Parse cache expiry using humantime
        let cache_expiry = humantime::parse_duration(cache_expiry_str)
            .with_context(|| format!("Invalid cache expiry format '{}'", cache_expiry_str))?;

        // If pregenerate_all is true, enable all types
        let (screen, large, original, annotated) = if pregenerate_all {
            (true, true, true, true)
        } else {
            (
                pregenerate_screen,
                pregenerate_large,
                pregenerate_original,
                pregenerate_annotated,
            )
        };

        Ok(Self {
            screen_enabled: screen,
            large_enabled: large,
            original_enabled: original,
            annotated_enabled: annotated,
            cache_expiry,
        })
    }

    /// Create from config module's PregenerationConfig
    pub fn from_config(config: Option<&crate::config::PregenerationConfig>) -> Self {
        if let Some(cfg) = config {
            Self {
                screen_enabled: cfg.enabled.unwrap_or(false) && cfg.screen.unwrap_or(true),
                large_enabled: cfg.enabled.unwrap_or(false) && cfg.large.unwrap_or(false),
                original_enabled: false,  // Not supported in config yet
                annotated_enabled: false, // Not supported in config yet
                cache_expiry: Duration::from_secs(86400 * 365), // 1 year default
            }
        } else {
            Self::default()
        }
    }

    /// Check if any pre-generation is enabled
    pub fn is_enabled(&self) -> bool {
        self.screen_enabled || self.large_enabled || self.original_enabled || self.annotated_enabled
    }

    /// Get list of enabled formats for logging
    pub fn enabled_formats(&self) -> Vec<&'static str> {
        let mut formats = Vec::new();
        if self.screen_enabled {
            formats.push("screen");
        }
        if self.large_enabled {
            formats.push("large");
        }
        if self.original_enabled {
            formats.push("original");
        }
        if self.annotated_enabled {
            formats.push("annotated");
        }
        formats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_flag_reports_package_version() {
        let error = match Cli::try_parse_from(["psf-guard", "--version"]) {
            Ok(_) => panic!("--version should exit after printing the package version"),
            Err(error) => error,
        };

        assert_eq!(error.kind(), clap::error::ErrorKind::DisplayVersion);
        assert!(error.to_string().contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn parses_user_commands() {
        let cli = Cli::try_parse_from([
            "psf-guard",
            "users",
            "add",
            "viewer",
            "--role",
            "read-only",
            "--email",
            "viewer@example.com",
            "--password-file",
            "viewer.secret",
        ])
        .unwrap();
        match cli.command {
            Commands::Users {
                action:
                    UserCommand::Add {
                        username,
                        role,
                        email,
                        password_file,
                        replace,
                        registry,
                    },
            } => {
                assert_eq!(username, "viewer");
                assert_eq!(role, UserRoleArg::ReadOnly);
                assert_eq!(email.as_deref(), Some("viewer@example.com"));
                assert_eq!(password_file.as_deref(), Some("viewer.secret"));
                assert!(!replace);
                assert!(registry.is_none());
            }
            _ => panic!("parsed the wrong command"),
        }
    }

    #[test]
    fn backup_parses_its_scope_and_dry_run() {
        let cli = Cli::try_parse_from([
            "psf-guard",
            "backup",
            "/backups",
            "--scope",
            "meta",
            "--dry-run",
            "--registry",
            "/tmp/registry.json",
        ])
        .unwrap();
        match cli.command {
            Commands::Backup {
                destination,
                scope,
                include_secrets,
                dry_run,
                registry,
                ..
            } => {
                assert_eq!(destination, "/backups");
                assert_eq!(scope, crate::backup::BackupScope::Meta);
                assert!(!include_secrets);
                assert!(dry_run);
                assert_eq!(registry.as_deref(), Some("/tmp/registry.json"));
            }
            _ => panic!("parsed the wrong command"),
        }
        let cli = Cli::try_parse_from(["psf-guard", "backup", "/backups"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Backup {
                scope: crate::backup::BackupScope::Full,
                ..
            }
        ));
    }

    #[test]
    fn test_statistical_options_to_grading_config_disabled() {
        let options = StatisticalOptions {
            enable_statistical: false,
            stat_hfr: true,
            hfr_stddev: 2.0,
            stat_stars: true,
            star_stddev: 2.0,
            stat_distribution: true,
            median_shift_threshold: 0.1,
            stat_clouds: true,
            cloud_threshold: 0.2,
            cloud_baseline_count: 5,
        };

        assert!(options.to_grading_config().is_none());
    }

    #[test]
    fn test_statistical_options_to_grading_config_enabled() {
        let options = StatisticalOptions {
            enable_statistical: true,
            stat_hfr: true,
            hfr_stddev: 1.5,
            stat_stars: false,
            star_stddev: 2.5,
            stat_distribution: true,
            median_shift_threshold: 0.15,
            stat_clouds: false,
            cloud_threshold: 0.25,
            cloud_baseline_count: 10,
        };

        let config = options.to_grading_config().unwrap();
        assert!(config.enable_hfr_analysis);
        assert_eq!(config.hfr_stddev_threshold, 1.5);
        assert!(!config.enable_star_count_analysis);
        assert_eq!(config.star_count_stddev_threshold, 2.5);
        assert!(config.enable_distribution_analysis);
        assert_eq!(config.median_shift_threshold, 0.15);
        assert!(!config.enable_cloud_detection);
        assert_eq!(config.cloud_threshold, 0.25);
        assert_eq!(config.cloud_baseline_count, 10);
    }
}
