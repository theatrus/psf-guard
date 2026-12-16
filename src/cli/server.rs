//! Arguments of the server, the worker, backups, flat groups, and the user
//! and token commands.

use super::*;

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

/// The options of `psf-guard backup`.
#[derive(clap::Args)]
pub struct BackupArgs {
    /// Folder the archive goes to. Created if missing.
    pub destination: String,

    /// What to back up: `meta` for the settings alone, `full` for the
    /// settings and every catalog.
    #[arg(long, value_enum, default_value_t = crate::backup::BackupScope::Full)]
    pub scope: crate::backup::BackupScope,

    /// Keep peer keys, collaboration tokens and server tokens in the
    /// archive, in the clear.
    #[arg(long)]
    pub include_secrets: bool,

    /// Show what would be copied and where, without writing anything.
    #[arg(long)]
    pub dry_run: bool,

    /// The database registry (defaults to the platform config
    /// directory).
    #[arg(long)]
    pub registry: Option<String>,

    /// The server's TOML configuration file, to back it up too.
    #[arg(short, long)]
    pub config: Option<String>,

    /// Director's store, when the server keeps it somewhere other than
    /// beside the registry.
    #[arg(long)]
    pub director_meta: Option<String>,
}

/// The options of `psf-guard flat-groups`.
#[derive(clap::Args)]
pub struct FlatGroupsArgs {
    /// The catalog (.sqlite) to measure.
    pub catalog: String,

    /// Folder for the working copy, the response planes and the report.
    #[arg(long)]
    pub work: String,

    /// Image folders that hold the lights, for light evidence and
    /// `--lights`.
    #[arg(long = "images", value_name = "DIR")]
    pub images: Vec<String>,

    /// Rewrite calibration paths in the copy, as FROM=TO, when the
    /// catalog was made on another machine. Repeat for more.
    #[arg(long = "map-prefix", value_name = "FROM=TO")]
    pub map_prefix: Vec<String>,

    /// Write the report as JSON here.
    #[arg(long)]
    pub report: Option<String>,

    /// Also show how each light's flats are chosen (reads each light's
    /// header).
    #[arg(long)]
    pub lights: bool,

    /// Copy the catalog again even when WORK already contains a copy, and
    /// measure everything again.
    #[arg(long)]
    pub fresh: bool,
}
