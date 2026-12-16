use anyhow::Context;
use clap::{Parser, Subcommand, ValueEnum};
use std::time::Duration;

mod analysis;
mod catalog;
mod rejects;
mod server;
mod studio;
mod sync;

pub use analysis::*;
pub use catalog::*;
pub use rejects::*;
pub use server::*;
pub use studio::*;
pub use sync::*;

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
