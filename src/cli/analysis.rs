//! Arguments of the commands that analyze, screen, stretch and draw FITS
//! files, and of the benchmarks.

use super::StackOrderArg;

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

/// The options of `psf-guard stack-snr`.
#[derive(clap::Args)]
pub struct StackSnrArgs {
    /// FITS or XISF files, or directories searched all the way down
    #[arg(required = true)]
    pub paths: Vec<String>,

    /// Integration order. `capture` is chronological and asks whether
    /// another night would help; `quality` puts the frames with the most
    /// and tightest stars first and asks which ones are worth keeping.
    #[arg(long, value_enum, default_value = "capture")]
    pub order: StackOrderArg,

    /// Write the curve and its reading here as JSON
    #[arg(long)]
    pub json: Option<std::path::PathBuf>,

    /// Write the curve here as CSV
    #[arg(long)]
    pub csv: Option<std::path::PathBuf>,

    /// Worker threads for the star detection a quality order needs
    #[arg(long)]
    pub threads: Option<usize>,

    /// Weight each frame by the inverse of its noise variance, relative
    /// to the first frame, instead of weighing every frame the same
    #[arg(long)]
    pub weight_by_noise: bool,
}

/// The options of `psf-guard stretch-to-png`.
#[derive(clap::Args)]
pub struct StretchToPngArgs {
    /// Path to FITS file
    pub fits_path: String,

    /// Output PNG path (if not provided, uses FITS filename with .png extension)
    #[arg(short, long)]
    pub output: Option<String>,

    /// MTF midtone balance factor (0.0-1.0, default: 0.2)
    #[arg(long, default_value = "0.2")]
    pub midtone_factor: f64,

    /// Shadow clipping in standard deviations (negative value, default: -2.8)
    #[arg(long, default_value = "-2.8")]
    pub shadow_clipping: f64,

    /// Apply logarithmic scaling instead of MTF stretch
    #[arg(long)]
    pub logarithmic: bool,

    /// Invert the image (black stars on white background)
    #[arg(long)]
    pub invert: bool,
}

/// The options of `psf-guard annotate-stars`.
#[derive(clap::Args)]
pub struct AnnotateStarsArgs {
    /// Path to FITS file
    pub fits_path: String,

    /// Output PNG path (if not provided, uses FITS filename with _annotated.png suffix)
    #[arg(short, long)]
    pub output: Option<String>,

    /// Maximum number of stars to annotate (default: 500)
    #[arg(long, default_value = "500")]
    pub max_stars: usize,

    /// Star detection algorithm to use: nina or hocusfocus
    #[arg(long, default_value = "hocusfocus")]
    pub detector: String,

    /// Star detection sensitivity (normal, high, highest) - only for nina detector
    #[arg(long, default_value = "normal")]
    pub sensitivity: String,

    /// MTF midtone balance factor (0.0-1.0, default: 0.2)
    #[arg(long, default_value = "0.2")]
    pub midtone_factor: f64,

    /// Shadow clipping in standard deviations (negative value, default: -2.8)
    #[arg(long, default_value = "-2.8")]
    pub shadow_clipping: f64,

    /// Color for star annotations (red, green, blue, yellow, cyan, magenta, white)
    #[arg(long, default_value = "red")]
    pub annotation_color: String,

    /// PSF fitting type (none, gaussian, moffat4)
    #[arg(long, default_value = "none")]
    pub psf_type: String,

    /// Enable verbose debug output
    #[arg(long, short)]
    pub verbose: bool,
}

/// The options of `psf-guard visualize-psf-multi`.
#[derive(clap::Args)]
pub struct VisualizePsfMultiArgs {
    /// Path to FITS file
    pub fits_path: String,

    /// Output PNG path
    #[arg(short, long)]
    pub output: Option<String>,

    /// Number of stars to visualize
    #[arg(long, default_value = "15")]
    pub num_stars: usize,

    /// PSF fitting type (gaussian or moffat4)
    #[arg(long, default_value = "moffat4")]
    pub psf_type: String,

    /// Sort criteria (r2, hfr, brightness)
    #[arg(long, default_value = "r2")]
    pub sort_by: String,

    /// Number of grid columns
    #[arg(long, default_value = "5")]
    pub grid_cols: usize,

    /// Star selection mode (top, regions, quality, corners)
    #[arg(long, default_value = "corners")]
    pub selection_mode: String,

    /// Enable verbose debug output
    #[arg(long, short)]
    pub verbose: bool,
}

/// The options of `psf-guard benchmark-detection`.
#[derive(clap::Args)]
pub struct BenchmarkDetectionArgs {
    /// JSON manifest: array of {path, telescope?, target?, filter?,
    /// grading_status?, nina_stars?, nina_hfr?}
    pub manifest: String,

    /// CSV output path
    #[arg(long, default_value = "benchmark-detection.csv")]
    pub output: String,

    /// Structure removal algorithm (filtered, atrous)
    #[arg(long, default_value = "filtered")]
    pub structure: String,

    /// Detection binning factor (1 = off)
    #[arg(long, default_value = "1")]
    pub binning: usize,

    /// Keep saturated stars detected and out of the HFR average
    #[arg(long)]
    pub keep_saturated: bool,

    /// PSF fitting type (none, gaussian, moffat4)
    #[arg(long, default_value = "none")]
    pub psf_type: String,

    /// Detection runs per frame; the median wall time is reported
    #[arg(long, default_value = "1")]
    pub runs: usize,

    /// Noise reduction radius override (default: detector default)
    #[arg(long)]
    pub noise_reduction: Option<usize>,

    /// Telescope-class preset: fixed (none), auto (classify each frame
    /// from its FOCALLEN/XPIXSZ headers), wide, standard, long
    #[arg(long, default_value = "fixed")]
    pub preset: String,

    /// Enable detector debug output
    #[arg(long, short)]
    pub verbose: bool,
}
