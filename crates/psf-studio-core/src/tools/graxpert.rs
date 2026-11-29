//! GraXpert as a provider of background extraction.
//!
//! GraXpert is a separate program a person installs. Its command line takes
//! an image file and writes the background its AI model finds:
//!
//! ```text
//! GraXpert -cli -cmd background-extraction <file> -output <name>
//!     -correction Subtraction -smoothing <0 to 1> -ai_version <version> -bg
//! ```
//!
//! - [`locate`] finds the program: the path given, else the one
//!   `PSF_GUARD_GRAXPERT` gives, else `PATH`, else the installers' own
//!   folders.
//! - [`GraXpert::schema`] is the provider's contract: the program's version
//!   and the background model it runs, which identify a result, and the
//!   settings **Smoothing** and **Correct by division**.
//! - [`GraXpert::extract`] runs one image through it.
//!
//! GraXpert rescales whatever it reads so the lowest sample is 0 and the
//! highest 1, and clips its corrected image to that range. So the image
//! goes to it on that scale already, as a 32-bit FITS file, and only its
//! background model is read back: the model is carried to the image's own
//! scale and the correction is applied there, by GraXpert's own rule, so
//! no sample of the image is clipped or rounded on the way.
//!
//! GraXpert downloads its background model from its own server the first
//! time it needs one. PSF Guard and PSF Studio never start that download:
//! the provider is offered only once a model is on this computer, and a run
//! asks for that model by its version.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use seiza_stacking::{
    ExternalParameterKind, ExternalParameterValue, ExternalToolParameter, ExternalToolRequest,
    ExternalToolSchema, LinearImage,
};

/// The provider's key in a stored step, an offer and a task.
pub const KEY: &str = "graxpert";
/// The provider's name, as the processing controls show it.
pub const NAME: &str = "GraXpert";
/// The setting that says how smooth the background model is.
pub const SMOOTHING: &str = "smoothing";
/// The setting that divides by the background model in place of
/// subtracting it.
pub const DIVISION: &str = "division";
/// The environment variable that gives the program, or `off`.
pub const VARIABLE: &str = "PSF_GUARD_GRAXPERT";

/// The folder of GraXpert's data folder that holds its background models,
/// one folder per version.
const MODELS_FOLDER: &str = "bge-ai-models";

/// GraXpert on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraXpert {
    executable: PathBuf,
    /// GraXpert's data folder, when it is not the one GraXpert uses for the
    /// person running this program.
    data: Option<PathBuf>,
}

/// What one background extraction asks of GraXpert.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// From 0, the model as the network gives it, to 1, the smoothest.
    pub smoothing: f64,
    /// Divide by the background model. Otherwise subtract it.
    pub division: bool,
}

impl Default for Settings {
    /// GraXpert's own defaults.
    fn default() -> Self {
        Self {
            smoothing: 0.0,
            division: false,
        }
    }
}

impl Settings {
    /// The settings a request gives, with the default for each it leaves
    /// out.
    pub fn of(request: &ExternalToolRequest) -> Result<Self, String> {
        let mut settings = Self::default();
        for (name, value) in &request.parameters {
            match (name.as_str(), value) {
                (SMOOTHING, ExternalParameterValue::Float(value)) => settings.smoothing = *value,
                (SMOOTHING, ExternalParameterValue::Int(value)) => {
                    settings.smoothing = *value as f64
                }
                (DIVISION, ExternalParameterValue::Bool(value)) => settings.division = *value,
                (SMOOTHING | DIVISION, _) => {
                    return Err(format!("GraXpert's setting {name} has the wrong type"));
                }
                _ => return Err(format!("GraXpert has no setting {name:?}")),
            }
        }
        if !(0.0..=1.0).contains(&settings.smoothing) {
            return Err(format!(
                "GraXpert's Smoothing is from 0 to 1, not {}",
                settings.smoothing
            ));
        }
        Ok(settings)
    }
}

/// Whether `PSF_GUARD_GRAXPERT=off` turns GraXpert off on this computer.
pub fn turned_off() -> bool {
    std::env::var_os(VARIABLE).is_some_and(|value| value.eq_ignore_ascii_case("off"))
}

/// GraXpert on this computer: the program `executable` gives, else the one
/// `PSF_GUARD_GRAXPERT` gives, else the first on `PATH`, else the first
/// standard install (see [`standard_installs`]). `PSF_GUARD_GRAXPERT=off`
/// finds none.
pub fn locate(executable: Option<&Path>) -> Option<GraXpert> {
    let variable = std::env::var_os(VARIABLE).filter(|path| !path.is_empty());
    if executable.is_none() && turned_off() {
        return None;
    }
    let found = executable
        .map(Path::to_path_buf)
        .or_else(|| variable.map(PathBuf::from))
        .or_else(on_path)
        .or_else(|| {
            standard_installs(std::env::consts::OS, &|name| std::env::var_os(name))
                .into_iter()
                .find(|candidate| candidate.is_file())
        })?;
    Some(GraXpert::at(found))
}

/// The first GraXpert program in a folder of `PATH`.
fn on_path() -> Option<PathBuf> {
    let folders = std::env::var_os("PATH")?;
    let names: &[&str] = if cfg!(windows) {
        &["GraXpert.exe", "graxpert.exe"]
    } else {
        &["GraXpert", "graxpert"]
    };
    std::env::split_paths(&folders)
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .find(|candidate| candidate.is_file())
}

/// Where GraXpert is on `os` when it is not on `PATH`, in the order tried.
/// `variable` reads an environment variable.
pub fn standard_installs(
    os: &str,
    variable: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let folder = |name: &str| {
        variable(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    match os {
        "macos" => [
            Some(PathBuf::from(
                "/Applications/GraXpert.app/Contents/MacOS/GraXpert",
            )),
            folder("HOME")
                .map(|home| home.join("Applications/GraXpert.app/Contents/MacOS/GraXpert")),
        ]
        .into_iter()
        .flatten()
        .collect(),
        "windows" => {
            let mut found: Vec<PathBuf> = ["ProgramFiles", "ProgramW6432"]
                .into_iter()
                .filter_map(folder)
                .map(|programs| programs.join("GraXpert").join("GraXpert.exe"))
                .collect();
            found.extend(
                folder("LOCALAPPDATA")
                    .map(|local| local.join("Programs").join("GraXpert").join("GraXpert.exe")),
            );
            found.dedup();
            found
        }
        _ => [
            folder("HOME").map(|home| home.join(".local/bin/graxpert")),
            Some(PathBuf::from("/usr/local/bin/graxpert")),
            Some(PathBuf::from("/opt/GraXpert/GraXpert")),
        ]
        .into_iter()
        .flatten()
        .collect(),
    }
}

/// Where [`locate`] looks when nothing gives the program, for a message
/// that says GraXpert was not found.
pub fn searched_places() -> String {
    let installs = standard_installs(std::env::consts::OS, &|name| std::env::var_os(name));
    let installs: Vec<String> = installs
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    format!("PATH, {}", installs.join(", "))
}

/// Why GraXpert cannot run when the program is not on this computer.
pub fn not_installed() -> String {
    format!(
        "GraXpert was not found on this computer. Install GraXpert, or set {VARIABLE} to the \
         program. Looked in: {}",
        searched_places()
    )
}

/// GraXpert's data folder on `os`, where it keeps the models it downloads:
/// the folders tried, in order. `variable` reads an environment variable.
pub fn data_folders(
    os: &str,
    variable: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let folder = |name: &str| {
        variable(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    match os {
        "macos" => folder("HOME")
            .map(|home| home.join("Library/Application Support/GraXpert"))
            .into_iter()
            .collect(),
        // The folder is named for the author and then for the program,
        // and both are GraXpert.
        "windows" => folder("LOCALAPPDATA")
            .map(|local| {
                vec![
                    local.join("GraXpert").join("GraXpert"),
                    local.join("GraXpert"),
                ]
            })
            .unwrap_or_default(),
        _ => folder("XDG_DATA_HOME")
            .or_else(|| folder("HOME").map(|home| home.join(".local/share")))
            .map(|share| share.join("GraXpert"))
            .into_iter()
            .collect(),
    }
}

/// The background models in one data folder, by version: each folder of
/// `bge-ai-models` that holds a `model.onnx`.
fn models_in(data: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(data.join(MODELS_FOLDER)) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("model.onnx").is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// The newest of `versions`, compared number by number: 1.0.10 is newer
/// than 1.0.9.
fn newest(versions: Vec<String>) -> Option<String> {
    let numbers = |version: &str| -> Vec<u64> {
        version
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    versions
        .into_iter()
        .max_by(|a, b| numbers(a).cmp(&numbers(b)).then_with(|| a.cmp(b)))
}

/// The version in what `GraXpert -v` prints: the word after `version:`.
fn version_in(output: &str) -> Option<String> {
    let (_, rest) = output.split_once("version:")?;
    rest.split_whitespace().next().map(str::to_string)
}

/// The version one program gave, with the file's size and time when it
/// was asked.
struct KnownVersion {
    program: PathBuf,
    bytes: u64,
    modified: Option<std::time::SystemTime>,
    version: String,
}

/// The version each program gave, so a program is asked once, and again
/// only after its file is replaced. Asking starts GraXpert, which takes
/// seconds.
static VERSIONS: Mutex<Vec<KnownVersion>> = Mutex::new(Vec::new());

impl GraXpert {
    /// The program at `executable`.
    pub fn at(executable: PathBuf) -> Self {
        Self {
            executable,
            data: None,
        }
    }

    /// The program with its data folder at `data`, in place of the one
    /// GraXpert uses for the person running this program. A test's
    /// stand-in keeps its models there.
    pub fn with_data(mut self, data: PathBuf) -> Self {
        self.data = Some(data);
        self
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    /// The program's version, as `GraXpert -v` prints it. Starts the
    /// program the first time, and again after the program's file changes.
    pub fn version(&self) -> Result<String, String> {
        let (bytes, modified) = std::fs::metadata(&self.executable)
            .map(|file| (file.len(), file.modified().ok()))
            .map_err(|error| format!("{}: {error}", self.executable.display()))?;
        let known = VERSIONS
            .lock()
            .expect("GraXpert versions")
            .iter()
            .find(|known| {
                known.program == self.executable
                    && known.bytes == bytes
                    && known.modified == modified
            })
            .map(|known| known.version.clone());
        if let Some(version) = known {
            return Ok(version);
        }
        let output = std::process::Command::new(&self.executable)
            .arg("-v")
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|error| format!("{} did not start: {error}", self.executable.display()))?;
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let version = version_in(&said).ok_or_else(|| {
            format!(
                "{} -v did not print GraXpert's version",
                self.executable.display()
            )
        })?;
        let mut versions = VERSIONS.lock().expect("GraXpert versions");
        versions.retain(|known| known.program != self.executable);
        versions.push(KnownVersion {
            program: self.executable.clone(),
            bytes,
            modified,
            version: version.clone(),
        });
        Ok(version)
    }

    /// The newest background model GraXpert has on this computer.
    pub fn model(&self) -> Option<String> {
        let folders = match &self.data {
            Some(data) => vec![data.clone()],
            None => data_folders(std::env::consts::OS, &|name| std::env::var_os(name)),
        };
        newest(folders.iter().flat_map(|data| models_in(data)).collect())
    }

    /// The provider's schema now, or why it cannot run on this computer,
    /// in words for a person. Its version is the program's with the
    /// background model's, so a result is kept under both.
    pub fn schema(&self) -> Result<ExternalToolSchema, String> {
        let version = self.version()?;
        let model = self.model().ok_or_else(|| {
            "GraXpert has no background model on this computer yet. Open GraXpert, choose AI \
             as the interpolation method and run a background extraction once: GraXpert then \
             downloads its model, and PSF Guard and PSF Studio never download it for you"
                .to_string()
        })?;
        Ok(schema(&version, &model))
    }

    /// Finds the background of `image` with GraXpert and returns the image
    /// with it taken out: subtracted, or divided out, with the image's
    /// level kept. `model` is the background model's version, as the
    /// schema the step was planned with gives it ([`model_of`]).
    /// `stopped` says whether a person stopped the run, which ends
    /// GraXpert.
    ///
    /// Every sample must be finite; the tool chain fills an image's
    /// uncovered pixels before a step and takes them out again after it.
    pub fn extract(
        &self,
        image: &LinearImage,
        settings: Settings,
        model: &str,
        stopped: &dyn Fn() -> bool,
        progress: &dyn Fn(f32),
    ) -> Result<LinearImage, String> {
        let (low, high) = image
            .data
            .iter()
            .copied()
            .filter(|sample| sample.is_finite())
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), sample| {
                (low.min(sample), high.max(sample))
            });
        // Also an image with no finite sample, which leaves the two apart
        // the wrong way round.
        if high <= low {
            return Err("GraXpert needs an image whose samples differ".into());
        }
        let span = high - low;
        let folder = tempfile::Builder::new()
            .prefix("psf-graxpert-")
            .tempdir()
            .map_err(|error| format!("GraXpert's working folder: {error}"))?;
        let input = folder.path().join("input.fits");
        let scaled = LinearImage::new(
            image.width,
            image.height,
            image.channels,
            image
                .data
                .iter()
                .map(|sample| ((sample - low) / span).clamp(0.0, 1.0))
                .collect(),
        )
        .map_err(|error| error.to_string())?;
        seiza_stacking::write_processed_image_fits_f32(&input, &scaled, &[], &[])
            .map_err(|error| format!("writing GraXpert's input: {error}"))?;
        drop(scaled);
        progress(0.05);

        let log = folder.path().join("graxpert.log");
        let output = folder.path().join("output");
        let said = std::fs::File::create(&log)
            .map_err(|error| format!("GraXpert's working folder: {error}"))?;
        let mut command = std::process::Command::new(&self.executable);
        command
            .arg("-cli")
            .args(["-cmd", "background-extraction"])
            .arg(&input)
            .arg("-output")
            .arg(&output)
            .args(["-correction", "Subtraction"])
            .args(["-smoothing", &settings.smoothing.to_string()])
            .args(["-ai_version", model])
            .arg("-bg")
            .current_dir(folder.path())
            .stdin(std::process::Stdio::null())
            .stdout(
                said.try_clone()
                    .map_err(|error| format!("GraXpert's working folder: {error}"))?,
            )
            .stderr(said);
        // GraXpert can be a program that starts the work in a process of
        // its own, so it runs in its own process group on Unix.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command
            .spawn()
            .map_err(|error| format!("{} did not start: {error}", self.executable.display()))?;
        let status = loop {
            if stopped() {
                end_with_children(&mut child);
                return Err("GraXpert was stopped".into());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
                Err(error) => return Err(format!("waiting for GraXpert: {error}")),
            }
        };
        // GraXpert adds the file type to the name it is given.
        let model_file = folder.path().join("output_background.fits");
        if !status.success() || !model_file.is_file() {
            let said = std::fs::read_to_string(&log).unwrap_or_default();
            let last: Vec<&str> = said.lines().rev().take(4).collect();
            let last: Vec<&str> = last.into_iter().rev().collect();
            return Err(format!(
                "GraXpert did not write a background model ({status}): {}",
                last.join(" | ")
            ));
        }
        progress(0.9);
        let background = crate::image_io::open_linear_frame(&model_file)
            .map_err(|error| format!("reading GraXpert's background model: {error}"))?
            .image;
        if (background.width, background.height, background.channels)
            != (image.width, image.height, image.channels)
        {
            return Err(format!(
                "GraXpert's background model is {} x {} pixels with {} channel(s), and the image \
                 is {} x {} with {}",
                background.width,
                background.height,
                background.channels,
                image.width,
                image.height,
                image.channels
            ));
        }
        let corrected = correct(image, &background, low, span, settings.division)?;
        progress(1.0);
        Ok(corrected)
    }
}

/// `image` with `background` taken out. `background` is on the scale the
/// image went to GraXpert on: `low` is its 0 and `low + span` its 1. Each
/// channel keeps its level: the background's mean is added back after a
/// subtraction, and a division is by the background over its mean, which
/// is GraXpert's own rule.
fn correct(
    image: &LinearImage,
    background: &LinearImage,
    low: f32,
    span: f32,
    division: bool,
) -> Result<LinearImage, String> {
    let channels = image.channels;
    let own_scale = |sample: f32| f64::from(sample) * f64::from(span) + f64::from(low);
    let mut sums = vec![0.0_f64; channels];
    let mut counts = vec![0_u64; channels];
    for (index, sample) in background.data.iter().enumerate() {
        if sample.is_finite() {
            sums[index % channels] += own_scale(*sample);
            counts[index % channels] += 1;
        }
    }
    let means: Vec<f64> = sums
        .iter()
        .zip(&counts)
        .map(|(sum, count)| sum / (*count).max(1) as f64)
        .collect();
    if division && means.iter().any(|mean| *mean <= 0.0) {
        return Err(
            "GraXpert's background model is not above zero, so the image cannot be divided by \
             it. Choose Subtraction"
                .into(),
        );
    }
    let data = image
        .data
        .iter()
        .zip(&background.data)
        .enumerate()
        .map(|(index, (sample, background))| {
            let mean = means[index % channels];
            let background = own_scale(*background);
            if !background.is_finite() {
                return *sample;
            }
            if division {
                // A model at or under zero has no ratio to divide by.
                if background <= mean * 1.0e-6 {
                    *sample
                } else {
                    (f64::from(*sample) * mean / background) as f32
                }
            } else {
                (f64::from(*sample) - background + mean) as f32
            }
        })
        .collect();
    LinearImage::new(image.width, image.height, channels, data).map_err(|error| error.to_string())
}

/// Ends `child` and the processes it started: on Unix the process group
/// the child leads, on Windows the child's process tree.
fn end_with_children(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // The child was started as the leader of its own group, so its
        // id is the group's. An id that does not fit is left to `kill`.
        if let Ok(group) = libc::pid_t::try_from(child.id())
            && group > 1
        {
            // SAFETY: `killpg` takes two integers and touches no memory.
            unsafe {
                libc::killpg(group, libc::SIGKILL);
            }
        }
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The provider's schema for a program version and a background model.
pub fn schema(version: &str, model: &str) -> ExternalToolSchema {
    ExternalToolSchema {
        schema_version: 6,
        cli_version: format!("{version} bge-ai {model}"),
        key: KEY.into(),
        name: NAME.into(),
        ml_version: None,
        licensed: true,
        license_message: None,
        parameters: vec![
            ExternalToolParameter {
                name: SMOOTHING.into(),
                flag: Some("-smoothing".into()),
                label: "Smoothing".into(),
                description: "How smooth the background model is: 0 follows the sky most \
                              closely, and 1 is the smoothest."
                    .into(),
                kind: ExternalParameterKind::Float {
                    default: Settings::default().smoothing,
                    min: 0.0,
                    max: 1.0,
                },
            },
            ExternalToolParameter {
                name: DIVISION.into(),
                flag: Some("-correction".into()),
                label: "Correct by division".into(),
                description: "Divide the image by the background model. When this is off, \
                              the model is subtracted."
                    .into(),
                kind: ExternalParameterKind::Bool {
                    default: Settings::default().division,
                },
            },
        ],
    }
}

/// The background model's version in a schema's version line.
pub fn model_of(schema: &ExternalToolSchema) -> Option<&str> {
    schema
        .cli_version
        .split_once(" bge-ai ")
        .map(|(_, model)| model)
}

/// GraXpert as an engine a [`super::host::LocalHost`] runs. A computer
/// without the program has the engine too, and it says why it cannot run.
pub struct GraXpertTool(pub Option<GraXpert>);

impl GraXpertTool {
    /// GraXpert as [`locate`] finds it on this computer.
    pub fn found() -> Self {
        Self(locate(None))
    }
}

impl super::host::ToolEngine for GraXpertTool {
    fn providers(&self) -> Vec<&'static str> {
        vec![KEY]
    }

    fn schema(&self, _provider: &str) -> Result<ExternalToolSchema, String> {
        self.0.as_ref().ok_or_else(not_installed)?.schema()
    }

    fn run(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        _headers: &[(String, seiza_fits::HeaderValue)],
        stopped: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<seiza_stacking::ProcessedStackImage, String> {
        let program = self.0.as_ref().ok_or_else(not_installed)?;
        let image = run_planned(program, schema, request, image, &|| stopped(), &|done| {
            progress(done)
        })?;
        Ok(seiza_stacking::ProcessedStackImage {
            image,
            stars: None,
            device: None,
            warnings: Vec::new(),
        })
    }
}

/// Runs a step planned with `schema` on `program`. A program whose version
/// or background model is not the schema's is refused: the result is kept
/// under the schema's version, so another must not write it.
pub fn run_planned(
    program: &GraXpert,
    schema: &ExternalToolSchema,
    request: &ExternalToolRequest,
    image: &LinearImage,
    stopped: &dyn Fn() -> bool,
    progress: &dyn Fn(f32),
) -> Result<LinearImage, String> {
    let here = program.schema()?;
    if here.cli_version != schema.cli_version {
        return Err(format!(
            "This computer runs GraXpert {}, not the {} the step was planned with. Run the \
             processing again",
            here.cli_version, schema.cli_version
        ));
    }
    let model = model_of(schema).ok_or("GraXpert's schema gives no background model")?;
    program.extract(image, Settings::of(request)?, model, stopped, progress)
}

/// A stand-in for GraXpert, for tests here and in PSF Guard: a script that
/// answers `-v`, records the arguments of a run, keeps the image it was
/// given, and writes the background model the test prepared.
#[doc(hidden)]
pub mod testing {
    use super::*;

    /// The version the stand-in prints.
    pub const VERSION: &str = "9.9.9";
    /// The background model the stand-in has.
    pub const MODEL: &str = "1.0.1";

    /// The arguments of the last run of the stand-in in `folder`.
    pub fn arguments(folder: &Path) -> String {
        std::fs::read_to_string(folder.join("arguments.txt"))
            .unwrap_or_default()
            .trim()
            .to_string()
    }

    /// The image the stand-in in `folder` was last given.
    pub fn seen(folder: &Path) -> PathBuf {
        folder.join("seen-input.fits")
    }

    // `shift` moves `%0` as well, so the script's folder is read before the
    // loop and the loop uses `shift /1`.
    const WINDOWS_SCRIPT: &str = "@echo off\r\n\
        set \"HERE=%~dp0\"\r\n\
        if \"%~1\"==\"-v\" (\r\n\
        echo INFO     GraXpert version: 9.9.9 release: Stand-in\r\n\
        exit /b 0\r\n\
        )\r\n\
        echo %* > \"%HERE%arguments.txt\"\r\n\
        copy /y \"%~4\" \"%HERE%seen-input.fits\" > nul\r\n\
        :next\r\n\
        if \"%~1\"==\"\" goto done\r\n\
        if \"%~1\"==\"-output\" set \"OUT=%~2\"\r\n\
        shift /1\r\n\
        goto next\r\n\
        :done\r\n\
        if exist \"%HERE%wait\" ping -n 60 127.0.0.1 > nul\r\n\
        copy /y \"%HERE%model.fits\" \"%OUT%_background.fits\" > nul\r\n\
        exit /b 0\r\n";

    const UNIX_SCRIPT: &str = "#!/bin/sh\n\
        here=$(dirname \"$0\")\n\
        if [ \"$1\" = \"-v\" ]; then\n\
        echo \"INFO     GraXpert version: 9.9.9 release: Stand-in\"\n\
        exit 0\n\
        fi\n\
        echo \"$@\" > \"$here/arguments.txt\"\n\
        cp \"$4\" \"$here/seen-input.fits\"\n\
        while [ $# -gt 0 ]; do\n\
        if [ \"$1\" = \"-output\" ]; then out=\"$2\"; fi\n\
        shift\n\
        done\n\
        if [ -f \"$here/wait\" ]; then sleep 60; fi\n\
        cp \"$here/model.fits\" \"${out}_background.fits\"\n";

    /// Writes the stand-in into `folder`, with one background model in its
    /// data folder, and returns it. A run writes `model` as its background
    /// model: an image on GraXpert's scale, where 0 is the lowest sample
    /// of the image it is given and 1 the highest. While `folder` holds a
    /// file named `wait`, a run sleeps for a minute and writes nothing.
    pub fn stand_in(folder: &Path, model: &LinearImage) -> GraXpert {
        let data = folder.join("data");
        let models = data.join(MODELS_FOLDER).join(MODEL);
        std::fs::create_dir_all(&models).expect("the stand-in's data folder");
        std::fs::write(models.join("model.onnx"), b"model").expect("the stand-in's model");
        seiza_stacking::write_processed_image_fits_f32(folder.join("model.fits"), model, &[], &[])
            .expect("the stand-in's background model");
        let (name, script) = if cfg!(windows) {
            ("graxpert-stand-in.cmd", WINDOWS_SCRIPT)
        } else {
            ("graxpert-stand-in.sh", UNIX_SCRIPT)
        };
        let program = folder.join(name);
        std::fs::write(&program, script).expect("the stand-in's script");
        make_runnable(&program);
        let program = GraXpert::at(program).with_data(data);
        // A script that another thread's new process still holds open for
        // writing cannot start yet: wait until this one does.
        for _ in 0..50 {
            if program.version().is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        program
    }

    #[cfg(unix)]
    fn make_runnable(program: &Path) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in's permissions");
    }

    #[cfg(not(unix))]
    fn make_runnable(_program: &Path) {}

    /// A background model for a `width` by `height` image of `channels`
    /// channels that rises from `floor` at the left edge by `rise` at the
    /// right, on GraXpert's 0 to 1 scale.
    pub fn rising_model(
        width: usize,
        height: usize,
        channels: usize,
        floor: f32,
        rise: f32,
    ) -> LinearImage {
        let data = (0..width * height * channels)
            .map(|index| {
                let x = (index / channels) % width;
                floor + rise * x as f32 / (width.max(2) - 1) as f32
            })
            .collect();
        LinearImage::new(width, height, channels, data).expect("the stand-in's model")
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{arguments, rising_model, seen, stand_in};
    use super::*;

    /// The rise of the stand-in's background model across the frame, on
    /// GraXpert's 0 to 1 scale, and the model's value at the left edge.
    const RISE: f32 = 0.2;
    const FLOOR: f32 = 0.1;

    fn request(settings: &[(&str, ExternalParameterValue)]) -> ExternalToolRequest {
        ExternalToolRequest {
            tool: KEY.into(),
            parameters: settings
                .iter()
                .map(|(name, value)| (name.to_string(), *value))
                .collect(),
            device: None,
        }
    }

    /// A frame of sky with the gradient the stand-in's model has, its
    /// lowest sample at `low` and one star at `high`.
    fn frame(width: usize, height: usize, low: f32, high: f32) -> LinearImage {
        let span = high - low;
        let mut data: Vec<f32> = (0..width * height)
            .map(|index| {
                let x = index % width;
                low + span * (FLOOR + RISE * x as f32 / (width - 1) as f32)
            })
            .collect();
        data[0] = low;
        data[width * height / 2 + width / 2] = high;
        LinearImage::new(width, height, 1, data).unwrap()
    }

    #[test]
    fn the_program_is_looked_for_in_each_system_s_own_places() {
        let variable = |name: &str| match name {
            "HOME" => Some(std::ffi::OsString::from("/home/ann")),
            "ProgramFiles" => Some(std::ffi::OsString::from("C:\\Program Files")),
            "LOCALAPPDATA" => Some(std::ffi::OsString::from("C:\\Users\\ann\\AppData\\Local")),
            _ => None,
        };
        let mac = standard_installs("macos", &variable);
        assert_eq!(
            mac[0],
            PathBuf::from("/Applications/GraXpert.app/Contents/MacOS/GraXpert")
        );
        assert_eq!(mac.len(), 2);
        assert_eq!(standard_installs("windows", &variable).len(), 2);
        assert_eq!(
            standard_installs("linux", &variable)[0],
            PathBuf::from("/home/ann/.local/bin/graxpert")
        );
        assert_eq!(
            data_folders("macos", &variable),
            [PathBuf::from(
                "/home/ann/Library/Application Support/GraXpert"
            )]
        );
        assert_eq!(
            data_folders("linux", &variable),
            [PathBuf::from("/home/ann/.local/share/GraXpert")]
        );
        assert_eq!(data_folders("windows", &variable).len(), 2);
        // With nothing known of the person, nothing is guessed.
        assert!(data_folders("macos", &|_| None).is_empty());
    }

    #[test]
    fn the_version_and_the_newest_model_identify_a_result() {
        assert_eq!(
            version_in("… INFO     GraXpert version: 3.1.0rc2 release: Umbriel\n").as_deref(),
            Some("3.1.0rc2")
        );
        assert_eq!(version_in("usage: GraXpert"), None);
        assert_eq!(
            newest(vec!["1.0.9".into(), "1.0.10".into(), "1.0.1".into()]).as_deref(),
            Some("1.0.10")
        );
        assert_eq!(newest(Vec::new()), None);
        let described = schema("3.1.0rc2", "1.0.1");
        assert_eq!(described.cli_version, "3.1.0rc2 bge-ai 1.0.1");
        assert_eq!(model_of(&described), Some("1.0.1"));
        assert_eq!(described.parameters[0].name, SMOOTHING);
        assert_eq!(described.parameters[1].name, DIVISION);
    }

    #[test]
    fn settings_are_read_from_a_request_and_checked() {
        assert_eq!(Settings::of(&request(&[])).unwrap(), Settings::default());
        let asked = Settings::of(&request(&[
            (SMOOTHING, ExternalParameterValue::Float(0.4)),
            (DIVISION, ExternalParameterValue::Bool(true)),
        ]))
        .unwrap();
        assert_eq!(
            asked,
            Settings {
                smoothing: 0.4,
                division: true
            }
        );
        assert!(
            Settings::of(&request(&[(SMOOTHING, ExternalParameterValue::Float(1.5))])).is_err()
        );
        assert!(Settings::of(&request(&[("stars", ExternalParameterValue::Bool(true))])).is_err());
    }

    #[test]
    fn a_computer_without_graxpert_or_its_model_says_what_to_do() {
        use crate::tools::host::ToolEngine;
        let why = GraXpertTool(None).schema(KEY).unwrap_err();
        assert!(why.contains("GraXpert was not found"), "{why}");
        assert!(why.contains(VARIABLE), "{why}");
        // The program without a background model is not offered, so no
        // run makes GraXpert download one.
        let folder = tempfile::tempdir().unwrap();
        let program = stand_in(folder.path(), &rising_model(4, 4, 1, FLOOR, RISE));
        std::fs::remove_dir_all(folder.path().join("data")).unwrap();
        let why = program.schema().unwrap_err();
        assert!(why.contains("no background model"), "{why}");
    }

    #[test]
    fn the_background_model_is_taken_out_on_the_image_s_own_scale() {
        let folder = tempfile::tempdir().unwrap();
        let program = stand_in(folder.path(), &rising_model(32, 16, 1, FLOOR, RISE));
        let described = program.schema().unwrap();
        assert_eq!(described.cli_version, "9.9.9 bge-ai 1.0.1");
        // Samples far outside 0 to 1, with a negative one, as a stack's
        // are.
        let (low, high) = (-600.0_f32, 60_000.0_f32);
        let image = frame(32, 16, low, high);
        let sky = |image: &LinearImage, x: usize| image.data[3 * image.width + x];
        assert!(sky(&image, 31) - sky(&image, 0) > 10_000.0);

        let run = |settings: &[(&str, ExternalParameterValue)]| {
            run_planned(
                &program,
                &described,
                &request(settings),
                &image,
                &|| false,
                &|_| {},
            )
        };
        let subtracted = run(&[]).unwrap();
        // The gradient is gone and the level is the model's mean.
        let level = low + (high - low) * (FLOOR + RISE / 2.0);
        for x in [1, 10, 31] {
            assert!(
                (sky(&subtracted, x) - level).abs() < 0.5,
                "{}",
                sky(&subtracted, x)
            );
        }
        // No sample is clipped: the lowest and the highest keep their
        // distance from the sky around them.
        let star = image.width * image.height / 2 + image.width / 2;
        assert!(subtracted.data[star] > high - 300.0);
        assert!(subtracted.data[0] < level - 6_000.0);
        // GraXpert was given the image on its own 0 to 1 scale, and asked
        // for the model this computer has.
        let given = crate::image_io::open_linear_frame(seen(folder.path()))
            .unwrap()
            .image;
        assert_eq!(given.data[0], 0.0);
        assert_eq!(given.data[star], 1.0);
        let asked = arguments(folder.path());
        assert!(
            asked.starts_with("-cli -cmd background-extraction "),
            "{asked}"
        );
        assert!(
            asked.ends_with("-correction Subtraction -smoothing 0 -ai_version 1.0.1 -bg"),
            "{asked}"
        );

        // Division flattens the same sky by ratio.
        let divided = run(&[(DIVISION, ExternalParameterValue::Bool(true))]).unwrap();
        assert!((sky(&divided, 1) - sky(&divided, 31)).abs() < 1.0);
        assert!((sky(&divided, 5) - level).abs() < 1.0);

        // Smoothing reaches GraXpert.
        run(&[(SMOOTHING, ExternalParameterValue::Float(0.75))]).unwrap();
        assert!(arguments(folder.path()).contains("-smoothing 0.75 "));

        // A step planned with another program or model is refused.
        let other = schema("9.9.9", "1.0.0");
        let refused = run_planned(&program, &other, &request(&[]), &image, &|| false, &|_| {});
        assert!(refused.unwrap_err().contains("planned with"));
    }

    #[test]
    fn a_stopped_run_ends_graxpert() {
        let folder = tempfile::tempdir().unwrap();
        let program = stand_in(folder.path(), &rising_model(8, 8, 1, FLOOR, RISE));
        std::fs::write(folder.path().join("wait"), b"").unwrap();
        let described = program.schema().unwrap();
        let image = frame(8, 8, 0.0, 1000.0);
        let started = std::time::Instant::now();
        // Stopped a little after GraXpert starts.
        let stopped = run_planned(
            &program,
            &described,
            &request(&[]),
            &image,
            &|| started.elapsed() > std::time::Duration::from_millis(400),
            &|_| {},
        );
        assert_eq!(stopped.unwrap_err(), "GraXpert was stopped");
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
    }
}
