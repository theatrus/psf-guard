//! Seiza's learned noise model on this computer.
//!
//! `seiza-model` links nothing native. It runs the model through ONNX
//! Runtime, which is opened at run time from a library on disk. Neither PSF
//! Guard nor PSF Studio fetches the library or the model by itself: a
//! person downloads them in PSF Guard, or gives the path of an ONNX Runtime
//! they installed. Until both are present the model is not offered.
//!
//! PSF Guard runs the model as a step of its processing chains, on its
//! server and its workers; PSF Studio runs it in its own process. Both use
//! this module, so both find the same downloads, plan a run with the same
//! [`Identity`] and write the same pixels.
//!
//! - [`Config`] says where the downloads are and what the model may use.
//! - [`SeizaEngine`] is the model through `seiza-model`; [`Engine`] is what
//!   a caller runs, so tests can stand in for it.
//! - [`NoiseModel`] is the model as a processing tool for a host with no
//!   job system of its own: its schema, or why it cannot run here, and a
//!   run on a pool of its own threads.

#[cfg(feature = "downloads")]
pub mod install;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use seiza_stacking::{
    ExternalParameterKind, ExternalParameterValue, ExternalToolParameter, ExternalToolRequest,
    ExternalToolSchema, LinearImage,
};
use serde::{Deserialize, Serialize};

/// The step's key in a processing chain, and its `--work` choice.
pub const TOOL: &str = "noise-model";
/// The step's name, as the processing controls show it.
pub const NAME: &str = "Seiza noise model";

/// The share of the pixel-scale grain the step removes.
pub const GRAIN: &str = "grain";
/// The share of the wider mottle the step removes.
pub const MOTTLE: &str = "mottle";
/// Seiza's defaults for `seiza model denoise`.
const DEFAULT_GRAIN: f64 = 0.7;
const DEFAULT_MOTTLE: f64 = 0.9;
/// The Gaussian scale, in pixels, that divides the grain from the mottle.
/// Seiza's default; part of [`Identity::version`], so a change makes new
/// cache identities.
const BAND_SCALE_PX: f32 = 5.0;

/// What a machine with no ONNX Runtime reports.
pub const RUNTIME_MISSING: &str = "ONNX Runtime is not installed";
/// What a machine with no noise model reports.
pub const MODEL_MISSING: &str = "The noise model is not installed";

/// Marks the model's card hash in [`Identity::version`].
const CARD_MARK: &str = ", card ";

/// The file name of ONNX Runtime's library on this platform.
#[cfg(target_os = "macos")]
pub const LIBRARY_FILE: &str = "libonnxruntime.dylib";
#[cfg(target_os = "windows")]
pub const LIBRARY_FILE: &str = "onnxruntime.dll";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const LIBRARY_FILE: &str = "libonnxruntime.so";

/// Gives the folder for the downloads, in place of PSF Guard's data folder.
pub const FOLDER_VARIABLE: &str = "PSF_GUARD_NOISE_MODEL_DIR";

/// Everything that decides a run's pixels besides the image and the
/// amounts: the model, by its card's hash, Seiza's output version, the
/// backend and the graph's precision. A worker offers it, a task demands
/// it, and a result's cache identity includes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    /// The model's name, such as `noise-v1-d33`.
    pub model: String,
    /// The SHA-256 of the model's card, which covers its graphs.
    pub card_sha256: String,
    /// `seiza_model::OUTPUT_VERSION` of the build that runs it.
    pub output_version: String,
    /// The backend, as Seiza spells it: `cpu`, `coreml-gpu`, and so on.
    pub backend: String,
    /// The graph's precision: `f32` or `f16`.
    pub precision: String,
    /// The version of the ONNX Runtime that runs it, such as `1.31.1`.
    /// Another release can round differently, so its results are not this
    /// one's.
    pub runtime: String,
}

impl Identity {
    /// The identity as one line. It is the step's schema version, so the
    /// chain's cache identity and the task's demand both include every part.
    pub fn version(&self) -> String {
        format!(
            "{} {} {}, seiza-model {}, band scale {BAND_SCALE_PX}, ONNX Runtime {}{CARD_MARK}{}",
            self.model,
            self.backend,
            self.precision,
            self.output_version,
            self.runtime,
            self.card_sha256
        )
    }

    /// The step's schema, in the shape the RC-Astro tools' schemas have, so
    /// one chain validates, hashes and runs both.
    pub fn schema(&self) -> ExternalToolSchema {
        let amount =
            |name: &str, label: &str, description: &str, default: f64| ExternalToolParameter {
                name: name.into(),
                flag: Some(format!("--{name}")),
                label: label.into(),
                description: description.into(),
                kind: ExternalParameterKind::Float {
                    default,
                    min: 0.0,
                    max: 1.0,
                },
            };
        ExternalToolSchema {
            schema_version: 1,
            cli_version: self.version(),
            key: TOOL.into(),
            name: NAME.into(),
            ml_version: None,
            licensed: true,
            license_message: None,
            parameters: vec![
                amount(
                    GRAIN,
                    "Grain",
                    "The share of the pixel-scale grain removed, from 0 to 1",
                    DEFAULT_GRAIN,
                ),
                amount(
                    MOTTLE,
                    "Mottle",
                    "The share of the wider mottle removed, from 0 to 1",
                    DEFAULT_MOTTLE,
                ),
            ],
        }
    }
}

/// A schema version without the card's hash, for a person to read:
/// `noise-v1-d33 cpu f32, seiza-model 0.1.0, band scale 5, ONNX Runtime 1.31.1`.
pub fn display_version(version: &str) -> &str {
    version.split(CARD_MARK).next().unwrap_or(version)
}

/// How much of the noise the model finds is removed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Amounts {
    pub grain: f32,
    pub mottle: f32,
}

impl Amounts {
    /// The amounts a chain step asks for; a parameter it leaves out keeps
    /// the schema's default.
    pub fn from_request(request: &ExternalToolRequest) -> Result<Self, String> {
        let amount = |name: &str, default: f64| -> Result<f32, String> {
            let value = match request.parameters.iter().find(|(key, _)| key == name) {
                None => default,
                Some((_, ExternalParameterValue::Float(value))) => *value,
                Some((_, ExternalParameterValue::Int(value))) => *value as f64,
                Some((_, ExternalParameterValue::Bool(_))) => {
                    return Err(format!("{NAME}: {name} must be a number"));
                }
            };
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("{NAME}: {name} = {value} is outside [0, 1]"));
            }
            Ok(value as f32)
        };
        Ok(Self {
            grain: amount(GRAIN, DEFAULT_GRAIN)?,
            mottle: amount(MOTTLE, DEFAULT_MOTTLE)?,
        })
    }

    fn bands(self) -> seiza_model::NoiseBands {
        seiza_model::NoiseBands {
            high: self.grain,
            low: self.mottle,
            scale_px: BAND_SCALE_PX,
        }
    }
}

/// Runs the model on this machine. PSF Guard's server and worker command
/// and PSF Studio use [`SeizaEngine`]; tests use a stand-in, since they
/// have no ONNX Runtime.
pub trait Engine: Send + Sync {
    /// The model this machine would run, or what is missing. Opens ONNX
    /// Runtime when its library is on disk.
    fn identity(&self) -> Result<Identity, String>;

    /// Run the model `wanted` over `image` and remove `amounts` of the noise
    /// it finds. `stop` is read between tiles; `progress` hears how much is
    /// done, from 0 to 1.
    fn denoise(
        &self,
        wanted: &Identity,
        image: &LinearImage,
        amounts: Amounts,
        stop: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<LinearImage, String>;
}

/// Where this machine's ONNX Runtime and model are, and what it may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// An ONNX Runtime a person installed: its library, or the folder that
    /// contains it. It wins over a downloaded one.
    pub onnxruntime: Option<PathBuf>,
    /// The folder the downloads go to.
    pub folder: PathBuf,
    /// Whether the model may run on a GPU. Off keeps it on the CPU.
    pub use_gpu: bool,
    /// The program that runs the model, as its messages name it: a process
    /// opens ONNX Runtime once, so some problems end with "Restart …".
    pub program: String,
}

impl Config {
    /// The downloads in PSF Guard's data folder, with `onnxruntime` given
    /// when a person set its path.
    pub fn new(onnxruntime: Option<PathBuf>, use_gpu: bool) -> Self {
        Self {
            onnxruntime: onnxruntime.filter(|path| !path.as_os_str().is_empty()),
            folder: default_folder(),
            use_gpu,
            program: PSF_GUARD.to_string(),
        }
    }

    /// The folder the model is installed in.
    pub fn models(&self) -> PathBuf {
        self.folder.join("models")
    }

    /// The folder of the downloaded ONNX Runtime in use. Each download has a
    /// folder of its own, which PSF Guard's download makes.
    pub fn runtime_folder(&self) -> PathBuf {
        current_folder(&self.folder).unwrap_or_else(|| self.folder.join("onnxruntime"))
    }

    /// ONNX Runtime's library, or what a person does to get one. A path that
    /// was set and leads nowhere is an error; it never falls through to
    /// another library.
    pub fn library(&self) -> Result<PathBuf, String> {
        if let Some(path) = &self.onnxruntime {
            return library_at(path).ok_or_else(|| {
                format!(
                    "The ONNX Runtime path {} is not the library {LIBRARY_FILE} or a folder that contains it",
                    path.display()
                )
            });
        }
        if let Some(path) = std::env::var_os("SEIZA_ONNXRUNTIME").filter(|path| !path.is_empty()) {
            let path = PathBuf::from(path);
            return library_at(&path).ok_or_else(|| {
                format!(
                    "SEIZA_ONNXRUNTIME gives {}, which is not the library {LIBRARY_FILE}",
                    path.display()
                )
            });
        }
        let mut places = vec![self.runtime_folder()];
        // Where a package puts a private copy: beside the executable, or in
        // `../lib/seiza` from it.
        if let Some(directory) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
        {
            if let Some(prefix) = directory.parent() {
                places.push(prefix.join("lib").join("seiza"));
            }
            places.push(directory);
        }
        places
            .iter()
            .map(|place| place.join(LIBRARY_FILE))
            .find(|path| path.is_file())
            .ok_or_else(|| RUNTIME_MISSING.to_string())
    }

    /// The installed noise model, or why there is none to run.
    pub fn bundle(&self) -> Result<seiza_model::ModelBundle, String> {
        seiza_model::ModelStore::new(self.models())
            .resolve(None, seiza_model::Task::Denoise)
            .map_err(|error| match error {
                seiza_model::ModelError::NoModelInstalled { .. } => MODEL_MISSING.to_string(),
                error => error.to_string(),
            })
    }
}

/// The library `path` gives: the file itself, or the one in that folder or
/// in its `lib` folder, as ONNX Runtime's release archive has it.
fn library_at(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    [path.join(LIBRARY_FILE), path.join("lib").join(LIBRARY_FILE)]
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// The program [`Config::new`] names in its messages.
pub const PSF_GUARD: &str = "PSF Guard";

/// The file that says which folder holds the ONNX Runtime in use. A new
/// download goes to a folder of its own and this file is switched to it, so
/// a library a process has open is never deleted from under it.
pub const CURRENT: &str = "onnxruntime.current";
/// Starts the name of each folder a download unpacks into.
pub const INSTALL_PREFIX: &str = "onnxruntime-";

/// The folder of the ONNX Runtime in use, when a download installed one.
pub fn current_folder(folder: &Path) -> Option<PathBuf> {
    let name = std::fs::read_to_string(folder.join(CURRENT)).ok()?;
    let name = name.trim();
    // The file gives a folder beside it, never a path.
    (name.starts_with(INSTALL_PREFIX) && !name.contains(['/', '\\'])).then(|| folder.join(name))
}

/// The release a download installed in `folder`, when its library is there.
pub fn installed_version(folder: &Path) -> Option<String> {
    let current = current_folder(folder)?;
    current.join(LIBRARY_FILE).is_file().then_some(())?;
    Some(
        std::fs::read_to_string(current.join("VERSION"))
            .ok()?
            .trim()
            .to_string(),
    )
}

/// Where the downloads go when nothing says otherwise: `noise-model` in
/// PSF Guard's data folder on this computer. PSF Studio reads the same
/// folder, so a model PSF Guard downloaded runs in both.
pub fn default_folder() -> PathBuf {
    if let Some(folder) = std::env::var_os(FOLDER_VARIABLE).filter(|folder| !folder.is_empty()) {
        return PathBuf::from(folder);
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("psf-guard")
        .join("noise-model")
}

/// What this machine has, for Settings and the worker's `status` command.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    /// ONNX Runtime's library, when one is on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_path: Option<String>,
    /// The version the library reports, once it is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_version: Option<String>,
    /// Why there is no usable ONNX Runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_problem: Option<String>,
    /// The installed model's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Why there is no usable model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_problem: Option<String>,
    /// What the next run uses, when both are usable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
    /// Each backend Seiza knows, and why it cannot run here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backends: Vec<BackendLine>,
    /// The folder the downloads go to.
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendLine {
    pub backend: String,
    /// Why it cannot run here; absent when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// Whether PSF Guard picks it. Seiza picks only backends it has
    /// measured on this kind of hardware.
    pub automatic: bool,
}

/// The model through `seiza-model` and ONNX Runtime.
pub struct SeizaEngine {
    config: Config,
}

impl SeizaEngine {
    pub fn new(config: Config) -> Arc<Self> {
        Arc::new(Self { config })
    }

    /// The Seiza options for `library`. Seiza would otherwise search for
    /// the library itself, and a failed search stays with the process until
    /// it restarts, so the path is given only once the file exists.
    fn options(library: PathBuf) -> seiza_model::BackendOptions {
        seiza_model::BackendOptions {
            library: Some(library),
            ..Default::default()
        }
    }

    /// Open ONNX Runtime at `library`. A process opens the library once: a
    /// library that failed, or another path set later, needs a restart.
    fn open_runtime(&self, library: &Path) -> Result<seiza_model::RuntimeInfo, String> {
        let program = &self.config.program;
        let info =
            seiza_model::runtime_info(&Self::options(library.to_path_buf())).map_err(|error| {
                format!(
                    "{error}. Restart {program} after you replace the library at {}",
                    library.display()
                )
            })?;
        if !same_file(&info.path, library) {
            return Err(format!(
                "{program} already opened ONNX Runtime at {}. Restart {program} to use {}",
                info.path.display(),
                library.display()
            ));
        }
        Ok(info)
    }

    /// The backend the model runs on here: the best Seiza picks for this
    /// machine, or the CPU when the GPU is turned off.
    fn backend(
        &self,
        bundle: &seiza_model::ModelBundle,
        options: &seiza_model::BackendOptions,
    ) -> Result<seiza_model::Backend, String> {
        if self.config.use_gpu {
            seiza_model::Backend::detect(bundle, options).map_err(|error| error.to_string())
        } else {
            Ok(seiza_model::Backend::Cpu)
        }
    }

    fn identity_of(
        bundle: &seiza_model::ModelBundle,
        backend: seiza_model::Backend,
        runtime: &seiza_model::RuntimeInfo,
    ) -> Identity {
        Identity {
            runtime: runtime.version.clone(),
            model: bundle.card().name.clone(),
            card_sha256: bundle.card_sha256().to_string(),
            output_version: seiza_model::OUTPUT_VERSION.into(),
            backend: backend.to_string(),
            precision: backend.default_precision().to_string(),
        }
    }

    /// What is on disk, without opening ONNX Runtime: for a process that
    /// must not load the library, such as the desktop app, whose own server
    /// may use another one. A process loads one ONNX Runtime for its life.
    /// The version is the downloaded release's; a library a person
    /// installed gives its path only.
    pub fn on_disk(&self) -> Installed {
        let mut installed = Installed {
            folder: self.config.folder.display().to_string(),
            ..Default::default()
        };
        match self.config.bundle() {
            Ok(bundle) => installed.model = Some(bundle.card().name.clone()),
            Err(problem) => installed.model_problem = Some(problem),
        }
        match self.config.library() {
            Ok(library) => {
                if library.starts_with(&self.config.folder) {
                    installed.runtime_version = installed_version(&self.config.folder);
                }
                installed.runtime_path = Some(library.display().to_string());
            }
            Err(problem) => installed.runtime_problem = Some(problem),
        }
        installed
    }

    /// What this machine has. Opens ONNX Runtime when its library is on
    /// disk; touches nothing else.
    pub fn installed(&self) -> Installed {
        let mut installed = Installed {
            folder: self.config.folder.display().to_string(),
            ..Default::default()
        };
        let bundle = match self.config.bundle() {
            Ok(bundle) => {
                installed.model = Some(bundle.card().name.clone());
                Some(bundle)
            }
            Err(problem) => {
                installed.model_problem = Some(problem);
                None
            }
        };
        let library = match self.config.library() {
            Ok(library) => library,
            Err(problem) => {
                installed.runtime_problem = Some(problem);
                return installed;
            }
        };
        installed.runtime_path = Some(library.display().to_string());
        let runtime = match self.open_runtime(&library) {
            Ok(info) => info,
            Err(problem) => {
                installed.runtime_problem = Some(problem);
                return installed;
            }
        };
        installed.runtime_version = Some(runtime.version.clone());
        let options = Self::options(library);
        installed.backends = seiza_model::Backend::available(&options)
            .into_iter()
            .map(|status| BackendLine {
                backend: status.backend.to_string(),
                unavailable: status.unavailable,
                automatic: status.automatic,
            })
            .collect();
        if let Some(bundle) = bundle {
            match self.backend(&bundle, &options) {
                Ok(backend) => {
                    installed.identity = Some(Self::identity_of(&bundle, backend, &runtime))
                }
                Err(problem) => installed.model_problem = Some(problem),
            }
        }
        installed
    }
}

/// Whether two paths are one file, where the system can tell.
fn same_file(left: &Path, right: &Path) -> bool {
    left == right
        || matches!(
            (std::fs::canonicalize(left), std::fs::canonicalize(right)),
            (Ok(left), Ok(right)) if left == right
        )
}

impl Engine for SeizaEngine {
    fn identity(&self) -> Result<Identity, String> {
        let bundle = self.config.bundle()?;
        let library = self.config.library()?;
        let runtime = self.open_runtime(&library)?;
        let backend = self.backend(&bundle, &Self::options(library))?;
        Ok(Self::identity_of(&bundle, backend, &runtime))
    }

    fn denoise(
        &self,
        wanted: &Identity,
        image: &LinearImage,
        amounts: Amounts,
        stop: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<LinearImage, String> {
        let bundle = self.config.bundle()?;
        let library = self.config.library()?;
        let runtime = self.open_runtime(&library)?;
        let options = Self::options(library);
        let backend = self.backend(&bundle, &options)?;
        let here = Self::identity_of(&bundle, backend, &runtime);
        if &here != wanted {
            return Err(format!(
                "This machine runs {}, not the {} the step was planned with. Apply the processing again",
                display_version(&here.version()),
                display_version(&wanted.version()),
            ));
        }
        let mut model = seiza_model::NoiseModel::open(&bundle, backend, &options)
            .map_err(|error| format!("The noise model could not open on {backend}: {error}"))?;
        let view =
            seiza_model::ImageView::new(&image.data, image.width, image.height, image.channels)
                .map_err(|error| error.to_string())?;
        let report = |step: seiza_model::Progress| {
            let done = step.channel * step.tiles + step.tile;
            let all = (step.channels * step.tiles).max(1);
            progress(done as f32 / all as f32);
        };
        let found = model
            .denoise(
                view,
                &seiza_model::DenoiseOptions {
                    progress: Some(&report),
                    cancel: Some(stop),
                },
            )
            .map_err(|error| match error {
                seiza_model::ModelError::Cancelled => "The noise model was stopped".to_string(),
                error => format!("The noise model failed: {error}"),
            })?;
        let data = found
            .blend(&amounts.bands())
            .map_err(|error| error.to_string())?;
        LinearImage::new(image.width, image.height, image.channels, data)
            .map_err(|error| error.to_string())
    }
}

/// The category the model's tool belongs to, as a list of processing tools
/// gives it: PSF Guard's `Category::Denoise`.
pub const CATEGORY: &str = "denoise";

/// One processing tool this module provides, as a list of tools gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Tool {
    /// The tool's key in a stored step.
    pub key: &'static str,
    /// `sharpen`, `denoise` or `star_removal`.
    pub category: &'static str,
    /// The tool's name, as a person reads it.
    pub name: &'static str,
}

/// The noise model as a processing tool, for a host that runs it in its own
/// process and has no job system to lease threads from: PSF Studio.
///
/// PSF Guard's server and workers do not use this type. They run
/// [`Engine::denoise`] inside a pool their own job system leased.
pub struct NoiseModel {
    engine: Arc<dyn Engine>,
    /// Where the downloads are looked for, for the message when they are
    /// missing.
    folder: PathBuf,
    program: String,
    threads: usize,
}

impl NoiseModel {
    /// The model as `config` finds it, run on `threads` threads; 0 uses as
    /// many as the computer has.
    pub fn new(config: Config, threads: usize) -> Self {
        Self {
            folder: config.folder.clone(),
            program: config.program.clone(),
            engine: SeizaEngine::new(config),
            threads,
        }
    }

    /// The tool over another engine, for tests, which have no ONNX Runtime.
    pub fn with_engine(engine: Arc<dyn Engine>, threads: usize) -> Self {
        Self {
            engine,
            folder: default_folder(),
            program: PSF_GUARD.to_string(),
            threads,
        }
    }

    /// The tools this module provides: the noise model.
    pub fn tools() -> &'static [Tool] {
        &[Tool {
            key: TOOL,
            category: CATEGORY,
            name: NAME,
        }]
    }

    fn known(provider: &str) -> Result<(), String> {
        if provider == TOOL {
            Ok(())
        } else {
            Err(format!("{provider} is not the Seiza noise model"))
        }
    }

    /// The model this computer would run, or what is missing, in the
    /// engine's own words: [`RUNTIME_MISSING`], [`MODEL_MISSING`], or a
    /// problem with a path or a library.
    pub fn identity(&self) -> Result<Identity, String> {
        self.engine.identity()
    }

    /// The tool's schema, as a list of tools gives it: its version, which
    /// is the model's [`Identity::version`], and its settings. When the
    /// model cannot run here, the reason says what is missing and where a
    /// person gets it. Opens ONNX Runtime when its library is on disk.
    pub fn tool_schema(&self, provider: &str) -> Result<ExternalToolSchema, String> {
        Self::known(provider)?;
        self.engine
            .identity()
            .map(|identity| identity.schema())
            .map_err(|problem| self.unavailable(&problem))
    }

    /// [`Self::tool_schema`] as JSON.
    pub fn schema(&self, provider: &str) -> Result<serde_json::Value, String> {
        serde_json::to_value(self.tool_schema(provider)?).map_err(|error| error.to_string())
    }

    /// Why the model cannot run here, for a person at this computer: what
    /// the engine found missing, and where it is installed. PSF Guard
    /// downloads both into the folder this program reads; another program,
    /// PSF Studio, installs them from its own Settings.
    pub fn unavailable(&self, problem: &str) -> String {
        let missing = match problem {
            RUNTIME_MISSING => "ONNX Runtime, which runs the model, is not on this computer",
            MODEL_MISSING => "the model's files are not on this computer",
            other => return format!("The Seiza noise model cannot run here: {other}"),
        };
        if self.program != PSF_GUARD {
            return format!(
                "The Seiza noise model cannot run here: {missing}. Install it in {}'s Settings, \
                 under Catalogs and models",
                self.program
            );
        }
        format!(
            "The Seiza noise model cannot run here: {missing}. PSF Guard downloads both in \
             Settings › Processing › Processing tools, into {}, where {} looks for them",
            self.folder.display(),
            self.program
        )
    }

    /// The request a stored step's settings make: `parameters` is an object
    /// of the schema's settings by name, such as `{"grain": 0.5}`. A
    /// setting left out keeps the schema's default; one the schema does not
    /// have is refused.
    pub fn request(parameters: &serde_json::Value) -> Result<ExternalToolRequest, String> {
        let mut request = ExternalToolRequest {
            tool: TOOL.into(),
            parameters: Vec::new(),
            device: None,
        };
        let settings = match parameters {
            serde_json::Value::Null => return Ok(request),
            serde_json::Value::Object(settings) => settings,
            _ => return Err(format!("{NAME}: its settings must be an object")),
        };
        for (name, value) in settings {
            if name != GRAIN && name != MOTTLE {
                return Err(format!("{NAME} has no setting named {name}"));
            }
            let value = value
                .as_f64()
                .ok_or_else(|| format!("{NAME}: {name} must be a number"))?;
            request
                .parameters
                .push((name.clone(), ExternalParameterValue::Float(value)));
        }
        Ok(request)
    }

    /// Runs the tool on `image` with a stored step's settings; see
    /// [`Self::request`] and [`Self::run_request`].
    pub fn run(
        &self,
        provider: &str,
        parameters: &serde_json::Value,
        image: &LinearImage,
        progress: &(dyn Fn(f32) + Sync),
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<LinearImage, String> {
        Self::known(provider)?;
        self.run_request(&Self::request(parameters)?, None, image, progress, stopped)
    }

    /// Runs the model on `image` and removes the request's amounts of the
    /// noise it finds, on a pool of this tool's threads. `planned` is the
    /// schema version the step was planned with, when the caller keeps
    /// results by it: a computer whose model is another fails the run
    /// instead of writing other pixels under that version. `stopped` is
    /// read between tiles; `progress` hears how much is done, from 0 to 1.
    pub fn run_request(
        &self,
        request: &ExternalToolRequest,
        planned: Option<&str>,
        image: &LinearImage,
        progress: &(dyn Fn(f32) + Sync),
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<LinearImage, String> {
        let amounts = Amounts::from_request(request)?;
        let here = self
            .engine
            .identity()
            .map_err(|problem| self.unavailable(&problem))?;
        if let Some(planned) = planned.filter(|planned| *planned != here.version()) {
            return Err(format!(
                "This computer runs {}, not the {} the step was planned with. Run the tools again",
                display_version(&here.version()),
                display_version(planned),
            ));
        }
        // Seiza does its own parallel work in the calling thread's pool.
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(self.threads)
            .thread_name(|index| format!("noise-model-{index}"))
            .build()
            .map_err(|error| format!("The noise model could not start its threads: {error}"))?;
        pool.install(|| {
            self.engine
                .denoise(&here, image, amounts, stopped, progress)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(model: &str) -> Identity {
        Identity {
            model: model.into(),
            card_sha256: "c".repeat(64),
            output_version: "0.1.0".into(),
            backend: "cpu".into(),
            precision: "f32".into(),
            runtime: "1.31.1".into(),
        }
    }

    /// A stand-in for the model, since tests have no ONNX Runtime: it
    /// "removes noise" by moving each pixel toward zero by the grain amount.
    struct Fixed {
        identity: Result<Identity, String>,
        threads: std::sync::atomic::AtomicUsize,
    }

    impl Fixed {
        fn new(identity: Result<Identity, String>) -> Arc<Self> {
            Arc::new(Self {
                identity,
                threads: std::sync::atomic::AtomicUsize::new(0),
            })
        }
    }

    impl Engine for Fixed {
        fn identity(&self) -> Result<Identity, String> {
            self.identity.clone()
        }

        fn denoise(
            &self,
            wanted: &Identity,
            image: &LinearImage,
            amounts: Amounts,
            stop: &(dyn Fn() -> bool + Sync),
            progress: &(dyn Fn(f32) + Sync),
        ) -> Result<LinearImage, String> {
            if self.identity.as_ref() != Ok(wanted) {
                return Err("This machine runs another model".into());
            }
            if stop() {
                return Err("The noise model was stopped".into());
            }
            self.threads.store(
                rayon::current_num_threads(),
                std::sync::atomic::Ordering::SeqCst,
            );
            progress(1.0);
            let mut output = image.clone();
            for sample in &mut output.data {
                *sample *= 1.0 - amounts.grain;
            }
            Ok(output)
        }
    }

    #[test]
    fn the_tool_lists_itself_and_gives_its_schema_or_what_is_missing() {
        assert_eq!(
            serde_json::to_value(NoiseModel::tools()).unwrap(),
            serde_json::json!([{ "key": "noise-model", "category": "denoise", "name": "Seiza noise model" }])
        );
        let tool = NoiseModel::with_engine(Fixed::new(Ok(identity("noise-v1"))), 2);
        let schema = tool.schema(TOOL).unwrap();
        assert_eq!(schema["key"], TOOL);
        assert_eq!(schema["cli_version"], identity("noise-v1").version());
        assert_eq!(schema["parameters"][0]["name"], GRAIN);
        assert!(tool.schema("nxt").is_err());
        // What is missing is said in a person's words, with where to get it.
        for (problem, said) in [
            (
                RUNTIME_MISSING,
                "ONNX Runtime, which runs the model, is not on this computer",
            ),
            (MODEL_MISSING, "the model's files are not on this computer"),
        ] {
            let missing = NoiseModel::with_engine(Fixed::new(Err(problem.into())), 0);
            let why = missing.schema(TOOL).unwrap_err();
            assert!(why.contains(said), "{why}");
            assert!(
                why.contains("Settings › Processing › Processing tools"),
                "{why}"
            );
        }
        let broken = NoiseModel::with_engine(Fixed::new(Err("the library is damaged".into())), 0);
        assert_eq!(
            broken.schema(TOOL).unwrap_err(),
            "The Seiza noise model cannot run here: the library is damaged"
        );
    }

    #[test]
    fn the_tool_runs_a_stored_step_s_settings_on_its_own_threads() {
        let engine = Fixed::new(Ok(identity("noise-v1")));
        let tool = NoiseModel::with_engine(engine.clone(), 3);
        let image = LinearImage::new(2, 1, 1, vec![1.0, 4.0]).unwrap();
        let ran = tool
            .run(
                TOOL,
                &serde_json::json!({ "grain": 0.5 }),
                &image,
                &|_| {},
                &|| false,
            )
            .unwrap();
        assert_eq!(ran.data, [0.5, 2.0]);
        assert_eq!(engine.threads.load(std::sync::atomic::Ordering::SeqCst), 3);
        // No settings keeps the schema's defaults.
        let defaults = tool
            .run(TOOL, &serde_json::Value::Null, &image, &|_| {}, &|| false)
            .unwrap();
        assert!((defaults.data[0] - 0.3).abs() < 1e-6);
        // Settings the schema does not have, or out of range, are refused.
        for refused in [
            serde_json::json!({ "strength": 1.0 }),
            serde_json::json!({ "grain": "much" }),
            serde_json::json!({ "grain": 1.5 }),
            serde_json::json!([0.5]),
        ] {
            assert!(tool
                .run(TOOL, &refused, &image, &|_| {}, &|| false)
                .is_err());
        }
        assert!(tool
            .run("nxt", &serde_json::Value::Null, &image, &|_| {}, &|| false)
            .is_err());
        // A step planned with another model does not run under its version.
        let request = NoiseModel::request(&serde_json::Value::Null).unwrap();
        let other = identity("noise-v2").version();
        let refused = tool
            .run_request(&request, Some(&other), &image, &|_| {}, &|| false)
            .unwrap_err();
        assert!(
            refused.contains("noise-v2") && refused.contains("noise-v1"),
            "{refused}"
        );
        let planned = identity("noise-v1").version();
        assert!(tool
            .run_request(&request, Some(&planned), &image, &|_| {}, &|| false)
            .is_ok());
        // A stop is heard.
        assert!(tool
            .run(TOOL, &serde_json::Value::Null, &image, &|_| {}, &|| true)
            .is_err());
    }

    /// A real run, for a computer that has the downloads where PSF Guard
    /// puts them (or in `PSF_GUARD_NOISE_MODEL_DIR`):
    /// `cargo test -p psf-studio-core --features noise-model the_real_model -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs ONNX Runtime and the model"]
    fn the_real_model_runs_through_the_tool() {
        let tool = NoiseModel::new(Config::new(None, true), 0);
        let schema = tool.tool_schema(TOOL).unwrap();
        println!("runs {}", display_version(&schema.cli_version));
        // A faint gradient with grain a pixel wide.
        let (width, height) = (512, 512);
        let data: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = (at % width, at / width);
                let mut hashed = (x as u64) << 32 | y as u64;
                hashed = (hashed ^ (hashed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                hashed = (hashed ^ (hashed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                let grain = ((hashed >> 40) as f32 / (1_u64 << 24) as f32 - 0.5) * 0.02;
                0.05 + 0.02 * x as f32 / width as f32 + grain
            })
            .collect();
        let image = LinearImage::new(width, height, 1, data).unwrap();
        let spread = |image: &LinearImage| {
            let mut differences: Vec<f32> = image
                .data
                .windows(2)
                .step_by(7)
                .map(|pair| (pair[0] - pair[1]).abs())
                .collect();
            differences.sort_by(f32::total_cmp);
            differences[differences.len() / 2]
        };
        let started = std::time::Instant::now();
        let after = tool
            .run(TOOL, &serde_json::Value::Null, &image, &|_| {}, &|| false)
            .unwrap();
        println!(
            "{width}×{height} in {:.2} s; median neighbour difference {} before, {} after",
            started.elapsed().as_secs_f64(),
            spread(&image),
            spread(&after)
        );
        assert_eq!((after.width, after.height), (width, height));
        assert!(spread(&after) < spread(&image));
    }

    fn request(parameters: &[(&str, ExternalParameterValue)]) -> ExternalToolRequest {
        ExternalToolRequest {
            tool: TOOL.into(),
            parameters: parameters
                .iter()
                .map(|(name, value)| (name.to_string(), *value))
                .collect(),
            device: None,
        }
    }

    #[test]
    fn a_step_keeps_the_schema_s_defaults_for_what_it_leaves_out() {
        assert_eq!(
            Amounts::from_request(&request(&[])).unwrap(),
            Amounts {
                grain: 0.7,
                mottle: 0.9
            }
        );
        assert_eq!(
            Amounts::from_request(&request(&[
                (GRAIN, ExternalParameterValue::Float(0.25)),
                (MOTTLE, ExternalParameterValue::Int(1)),
            ]))
            .unwrap(),
            Amounts {
                grain: 0.25,
                mottle: 1.0
            }
        );
        let refused =
            Amounts::from_request(&request(&[(GRAIN, ExternalParameterValue::Float(1.5))]))
                .unwrap_err();
        assert!(refused.contains("outside"), "{refused}");
    }

    #[test]
    fn the_schema_version_carries_every_part_of_the_identity() {
        let identity = identity("noise-v1-d33");
        let version = identity.version();
        for (part, changed) in [
            (
                "model",
                Identity {
                    model: "noise-v2".into(),
                    ..identity.clone()
                },
            ),
            (
                "card",
                Identity {
                    card_sha256: "d".repeat(64),
                    ..identity.clone()
                },
            ),
            (
                "output version",
                Identity {
                    output_version: "0.2.0".into(),
                    ..identity.clone()
                },
            ),
            (
                "backend",
                Identity {
                    backend: "coreml-gpu".into(),
                    ..identity.clone()
                },
            ),
            (
                "precision",
                Identity {
                    precision: "f16".into(),
                    ..identity.clone()
                },
            ),
            (
                "ONNX Runtime",
                Identity {
                    runtime: "1.32.0".into(),
                    ..identity.clone()
                },
            ),
        ] {
            assert_ne!(changed.version(), version, "{part}");
        }
        assert_eq!(identity.schema().cli_version, version);
        assert_eq!(
            display_version(&version),
            "noise-v1-d33 cpu f32, seiza-model 0.1.0, band scale 5, ONNX Runtime 1.31.1"
        );
        let schema = identity.schema();
        assert_eq!(schema.key, TOOL);
        assert!(schema.licensed);
        assert_eq!(
            schema
                .parameters
                .iter()
                .map(|parameter| parameter.name.as_str())
                .collect::<Vec<_>>(),
            [GRAIN, MOTTLE]
        );
    }

    #[test]
    fn a_set_path_is_the_library_or_its_folder_and_never_falls_through() {
        let folder = tempfile::tempdir().unwrap();
        let config = |onnxruntime: Option<PathBuf>| Config {
            onnxruntime,
            folder: folder.path().join("downloads"),
            use_gpu: true,
            program: PSF_GUARD.into(),
        };
        // Nothing set and nothing downloaded.
        let missing = config(None).library();
        if std::env::var_os("SEIZA_ONNXRUNTIME").is_none() {
            assert_eq!(missing.unwrap_err(), "ONNX Runtime is not installed");
        }
        // A release archive unpacks to `lib/<library>`.
        let lib = folder.path().join("onnxruntime-1.0").join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join(LIBRARY_FILE), b"library").unwrap();
        for given in [
            lib.join(LIBRARY_FILE),
            lib.clone(),
            lib.parent().unwrap().to_path_buf(),
        ] {
            assert_eq!(
                config(Some(given.clone())).library().unwrap(),
                lib.join(LIBRARY_FILE),
                "{}",
                given.display()
            );
        }
        // A downloaded copy does not stand in for a set path that is wrong.
        let downloaded = folder.path().join("downloads").join("onnxruntime-1.0-a");
        std::fs::create_dir_all(&downloaded).unwrap();
        std::fs::write(
            folder.path().join("downloads").join(CURRENT),
            "onnxruntime-1.0-a",
        )
        .unwrap();
        assert_eq!(config(None).runtime_folder(), downloaded);
        std::fs::write(downloaded.join(LIBRARY_FILE), b"library").unwrap();
        let wrong = config(Some(folder.path().join("nowhere")))
            .library()
            .unwrap_err();
        assert!(wrong.contains("nowhere"), "{wrong}");
        if std::env::var_os("SEIZA_ONNXRUNTIME").is_none() {
            assert_eq!(
                config(None).library().unwrap(),
                downloaded.join(LIBRARY_FILE)
            );
        }
    }

    #[test]
    fn a_machine_with_no_model_reports_it_without_opening_onnx_runtime() {
        let folder = tempfile::tempdir().unwrap();
        let engine = SeizaEngine::new(Config {
            onnxruntime: None,
            folder: folder.path().to_path_buf(),
            use_gpu: true,
            program: PSF_GUARD.into(),
        });
        assert_eq!(
            engine.identity().unwrap_err(),
            "The noise model is not installed"
        );
        let installed = engine.installed();
        assert_eq!(installed.model, None);
        assert_eq!(
            installed.model_problem.as_deref(),
            Some("The noise model is not installed")
        );
        assert_eq!(installed.identity, None);
        assert_eq!(installed.runtime_version, None);
    }
}
