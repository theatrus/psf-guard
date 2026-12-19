//! Arguments of the `psf-guard studio` commands.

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
    pub project: psf_stacking::ids::ProjectId,

    /// The target's ID
    #[arg(long)]
    pub target: psf_stacking::ids::TargetId,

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
    pub project: Option<psf_stacking::ids::ProjectId>,

    /// The target's ID
    #[arg(long)]
    pub target: Option<psf_stacking::ids::TargetId>,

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

/// The options of `psf-guard studio-prepare`.
#[derive(clap::Args)]
pub struct StudioPrepareArgs {
    /// The folder studio-sources downloaded the channel stacks to
    #[arg(long)]
    pub sources: String,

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

/// The options of `psf-guard studio-tool`.
#[derive(clap::Args)]
pub struct StudioToolArgs {
    /// The image: a FITS file of one channel or three
    #[arg(long)]
    pub input: String,

    /// The tool, as JSON: {"provider": "nxt", "parameters": {...}}
    #[arg(long)]
    pub tool: String,

    /// Where the result is written, as a 32-bit FITS file
    #[arg(long)]
    pub output: String,

    /// Where the stars a star removal took out are written
    #[arg(long)]
    pub stars: Option<String>,

    /// The folder each run's result is kept in
    #[arg(long)]
    pub cache: String,

    /// Run the tool a second time on the image shifted by half a tile
    /// and average the two
    #[arg(long)]
    pub shifted: bool,
}
