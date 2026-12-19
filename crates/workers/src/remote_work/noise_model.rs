//! One of Seiza's learned models over one image, as a worker task: the
//! noise model or the sharpen model. Seiza's star removal model is not a
//! worker task: PSF Studio runs it in its own process.
//!
//! A model is a step of the processing chain beside the RC-Astro tools, and
//! needs no RC-Astro license: the sharpen model is a sharpening step, which
//! runs first, and the noise model a noise reduction step, which runs after
//! sharpening and before star removal. The server writes the image to
//! `input.fits` and sends which model the step runs and the step's
//! settings. The worker runs the model and writes `processed.fits`.
//!
//! `seiza-model` links nothing native. It runs a model through ONNX
//! Runtime, which is opened at run time from a library on disk. PSF Guard
//! never fetches the library or a model by itself: a person downloads them
//! (see [`install`]), or gives the path of an ONNX Runtime they installed.
//! A model's step is not offered until its files and ONNX Runtime are both
//! present.
//!
//! The models themselves, where their downloads are found and what
//! identifies a run are in `psf_studio_core::noise_model`, which PSF Studio
//! runs too; this module re-exports them at the paths PSF Guard has always
//! used.

pub use psf_studio_core::noise_model::install;

use std::path::Path;

pub use psf_studio_core::noise_model::{
    computer_has_both_engines, default_folder, display_version, running_app_library, Amounts,
    BackendLine, Config, Engine, Identity, Installed, Model, ModelState, SeizaEngine, Settings,
    Sharpening, FOLDER_VARIABLE, GRAIN, LIBRARY_FILE, MODEL_MISSING, MOTTLE, NAME, RUNTIME_MISSING,
    SHARPEN_MODEL_MISSING, SHARPEN_NAME, SHARPEN_TOOL, TOOL,
};
use seiza_stacking::{ExternalToolRequest, ExternalToolSchema};
use serde::{Deserialize, Serialize};

use super::rc_astro::StepResult;

pub const INPUT: &str = super::rc_astro::INPUT;
pub const PROCESSED: &str = super::rc_astro::PROCESSED;

/// What the server sends with the image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepSpec {
    /// The model the step was planned with, as [`Identity::version`] writes
    /// it. A worker whose own differs fails the task instead of writing
    /// other pixels under this identity.
    pub version: String,
    /// What the step asks of its model: `amounts` for the noise model, as
    /// its task has always had, or `sharpen` for the sharpen model.
    #[serde(flatten)]
    pub settings: Settings,
    /// A person waits for the result.
    #[serde(default)]
    pub person: bool,
    /// The workers the job that waits for this step leased on the server.
    /// The server's own worker runs on them; another machine uses its own.
    #[serde(default)]
    pub threads: usize,
}

/// The message when no machine has the noise model, with what to do.
pub const NOT_INSTALLED: &str =
    "The noise model is not installed on this server or on a connected worker. \
     Open Settings › Processing › Processing tools and click Download";
/// The message when no machine has the sharpen model, with what to do.
pub const SHARPEN_NOT_INSTALLED: &str =
    "The sharpen model is not installed on this server or on a connected worker. \
     Open Settings › Processing › Processing tools and click Download";

/// One of Seiza's models as a provider of processing steps.
pub struct SeizaModelEngine(pub Model);

impl super::steps::StepRunner for SeizaModelEngine {
    fn offers(&self, tools: &super::LocalTools) -> (Vec<ExternalToolSchema>, Option<String>) {
        // What is missing is not a problem to report: the model is an
        // optional download.
        let schema = tools
            .seiza_models
            .as_ref()
            .and_then(|engine| engine.identity(self.0).ok())
            .map(|identity| identity.schema());
        (schema.into_iter().collect(), None)
    }

    fn payload(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        _headers: &[(String, seiza_fits::HeaderValue)],
        person: bool,
        threads: usize,
    ) -> Result<serde_json::Value, String> {
        serde_json::to_value(StepSpec {
            version: schema.cli_version.clone(),
            settings: Settings::from_schema(schema, request)?,
            person,
            threads,
        })
        .map_err(|error| error.to_string())
    }

    fn outputs(&self) -> Vec<(String, bool)> {
        vec![(PROCESSED.into(), true)]
    }

    /// The noise model keeps the image's holes from the network itself, as
    /// its card asks. The sharpen model's card has no such guard, so the
    /// chain fills the holes before it runs.
    fn reads_holes(&self) -> bool {
        self.0 == Model::Noise
    }

    fn run(
        &self,
        payload: serde_json::Value,
        context: super::steps::RunContext<'_>,
    ) -> Result<serde_json::Value, String> {
        let noun = self.0.noun();
        let spec: StepSpec = serde_json::from_value(payload)
            .map_err(|error| format!("The {noun} task could not be read: {error}"))?;
        if spec.settings.kind() != self.0 {
            return Err(format!(
                "The {noun} task carries the settings of the {}",
                spec.settings.kind().noun()
            ));
        }
        let tools = context.tools;
        let engine = tools
            .seiza_models
            .as_ref()
            .ok_or_else(|| format!("The {noun} is not installed on this worker"))?;
        let input = context
            .inputs
            .get(INPUT)
            .ok_or_else(|| format!("The {noun} task has no input image"))?;
        // On this server the job that waits for the step already leased its
        // workers, and the step runs on those. Leasing again would be left
        // one thread, since the job holds the budget.
        let compute = match &tools.compute {
            _ if tools.this_server && spec.threads > 0 => super::Compute {
                threads: spec.threads,
                hold: None,
            },
            Some(source) => source(spec.person),
            None => super::Compute {
                threads: (psf_stacking::concurrency::logical_cores() / tools.slots.max(1)).max(1),
                hold: None,
            },
        };
        // Tiles finish on Seiza's threads, so the report is shared with
        // them. Each whole percent is reported once.
        let report = std::sync::Mutex::new((context.report, 0.0f32));
        let stop = context.stop;
        let stopped = || stop.requested();
        let result = run(
            engine.as_ref(),
            &spec,
            input,
            context.output_dir,
            compute.threads,
            &stopped,
            &|fraction| {
                let mut report = report
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if fraction >= report.1 + 0.01 || fraction >= 1.0 {
                    report.1 = fraction;
                    report.0.fraction(fraction);
                }
                drop(report);
                // Seiza reports after each tile, on the thread that runs
                // them in turn, so waiting here pauses the run between
                // tiles. Automatic work yields to a person's this way.
                if let (false, Some(wait)) = (spec.person, &tools.yield_to_person) {
                    wait(&stopped);
                }
            },
        )?;
        drop(compute.hold);
        serde_json::to_value(result).map_err(|error| error.to_string())
    }

    fn missing(&self) -> (&'static str, super::steps::Remedy) {
        match self.0 {
            Model::Noise => (NOT_INSTALLED, super::steps::Remedy::DownloadNoiseModel),
            Model::Sharpen => (
                SHARPEN_NOT_INSTALLED,
                super::steps::Remedy::DownloadSharpenModel,
            ),
            Model::Starless => (
                super::steps::STUDIO_ONLY,
                super::steps::Remedy::RunInPsfStudio,
            ),
        }
    }
}

/// This server's ONNX Runtime path, from Settings.
static LOCAL_ONNXRUNTIME: std::sync::RwLock<Option<std::path::PathBuf>> =
    std::sync::RwLock::new(None);
/// Whether this server's models run on the GPU and the Neural Engine at once.
static LOCAL_BOTH_ENGINES: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Use `settings` for every run and probe on this server from now on. ONNX
/// Runtime opens once per process, so a path changed after a run needs a
/// restart; the capabilities say so.
pub fn configure_local(settings: Option<&psf_guard_core::db_registry::NoiseModelSettings>) {
    *LOCAL_ONNXRUNTIME
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = settings
        .and_then(|settings| settings.onnxruntime.as_deref())
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from);
    LOCAL_BOTH_ENGINES.store(
        settings.is_some_and(|settings| settings.both_engines),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Where this server's ONNX Runtime and models are, whether a model may
/// use the GPU (Settings › GPU's main switch, as stacking reads it), and
/// whether it runs on the GPU and the Neural Engine at once.
pub fn local_config() -> Config {
    Config::new(
        LOCAL_ONNXRUNTIME
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone(),
        psf_stacking::stacking::gpu::current().enabled,
    )
    .with_both_engines(LOCAL_BOTH_ENGINES.load(std::sync::atomic::Ordering::Relaxed))
}

/// Run the step: read `input`, run the model on `threads` threads, and write
/// the result into `output_dir`.
pub fn run(
    engine: &dyn Engine,
    spec: &StepSpec,
    input: &Path,
    output_dir: &Path,
    threads: usize,
    stop: &(dyn Fn() -> bool + Sync),
    progress: &(dyn Fn(f32) + Sync),
) -> Result<StepResult, String> {
    let model = spec.settings.kind();
    let here = engine.identity(model)?;
    if here.version() != spec.version {
        return Err(format!(
            "This machine runs {}, not the {} the step was planned with. Apply the processing again",
            display_version(&here.version()),
            display_version(&spec.version),
        ));
    }
    let image = super::rc_astro::read_image(input)?;
    // Seiza does its own parallel work in the calling thread's pool.
    let pool = psf_stacking::concurrency::ComputePool::take(model.tool(), threads)
        .map_err(|error| format!("The {} could not start its threads: {error}", model.noun()))?;
    let processed = pool.install(|| engine.run(&here, &image, spec.settings, stop, progress))?;
    super::rc_astro::write_image(&output_dir.join(PROCESSED), &processed)?;
    Ok(StepResult {
        device: Some(here.backend),
        warnings: Vec::new(),
    })
}

/// A stand-in for tests, which have no ONNX Runtime: the noise model
/// "removes noise" by moving each pixel toward zero by the grain amount,
/// and the sharpen model multiplies each pixel by the stars' share.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;
    use seiza_stacking::LinearImage;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    pub struct FixedEngine {
        /// The models this machine has, or why it runs none.
        pub models: Result<Vec<Identity>, String>,
        pub runs: AtomicUsize,
        /// The size of the pool the last run was given.
        pub threads: AtomicUsize,
    }

    impl FixedEngine {
        /// A machine with one model. A name that starts with `sharpen` is
        /// a sharpen model's.
        pub fn new(model: &str) -> Arc<Self> {
            Self::with(&[model])
        }

        /// A machine with each of `models`.
        pub fn with(models: &[&str]) -> Arc<Self> {
            Arc::new(Self {
                models: Ok(models.iter().map(|model| identity(model)).collect()),
                runs: AtomicUsize::new(0),
                threads: AtomicUsize::new(0),
            })
        }

        pub fn missing(problem: &str) -> Arc<Self> {
            Arc::new(Self {
                models: Err(problem.into()),
                runs: AtomicUsize::new(0),
                threads: AtomicUsize::new(0),
            })
        }
    }

    pub fn identity(model: &str) -> Identity {
        Identity {
            model: model.into(),
            card_sha256: "c".repeat(64),
            output_version: "0.1.0".into(),
            backend: "cpu".into(),
            precision: "f32".into(),
            runtime: "1.31.1".into(),
            sharpen: model.starts_with("sharpen").then_some(
                psf_studio_core::noise_model::SharpenCard {
                    stars: 0.5,
                    rest: 0.75,
                    sharpest: 0.25,
                },
            ),
            starless: None,
            catalogs: None,
        }
    }

    impl Engine for FixedEngine {
        fn identity(&self, model: Model) -> Result<Identity, String> {
            self.models
                .clone()?
                .into_iter()
                .find(|identity| identity.kind() == model)
                .ok_or_else(|| model.missing().to_string())
        }

        fn run(
            &self,
            wanted: &Identity,
            image: &LinearImage,
            settings: Settings,
            stop: &(dyn Fn() -> bool + Sync),
            progress: &(dyn Fn(f32) + Sync),
        ) -> Result<LinearImage, String> {
            if self.identity(settings.kind()).as_ref() != Ok(wanted) {
                return Err("This machine runs another model".into());
            }
            if stop() {
                return Err(format!("The {} was stopped", settings.kind().noun()));
            }
            self.runs.fetch_add(1, Ordering::SeqCst);
            self.threads
                .store(rayon::current_num_threads(), Ordering::SeqCst);
            progress(1.0);
            let factor = match settings {
                Settings::Noise(amounts) => 1.0 - amounts.grain,
                Settings::Sharpen(asked) => asked.stars,
            };
            let mut output = image.clone();
            for sample in &mut output.data {
                *sample *= factor;
            }
            Ok(output)
        }

        /// A worker does not run the star removal model.
        fn remove_stars(
            &self,
            _wanted: &Identity,
            _image: &LinearImage,
            _headers: &[(String, seiza_fits::HeaderValue)],
            _settings: psf_studio_core::noise_model::StarRemoval,
            _stop: &(dyn Fn() -> bool + Sync),
            _progress: &(dyn Fn(f32) + Sync),
        ) -> Result<psf_studio_core::noise_model::StarsRemoved, String> {
            Err(crate::remote_work::steps::STUDIO_ONLY.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seiza_stacking::LinearImage;
    use std::path::PathBuf;

    #[test]
    fn the_task_writes_what_the_engine_returns() {
        let folder = tempfile::tempdir().unwrap();
        let input = folder.path().join(INPUT);
        let image = LinearImage::new(2, 2, 1, vec![1.0, 2.0, f32::NAN, 4.0]).unwrap();
        crate::remote_work::rc_astro::write_image(&input, &image).unwrap();
        let engine = testing::FixedEngine::new("noise-v1");
        let spec = StepSpec {
            version: testing::identity("noise-v1").version(),
            settings: Settings::Noise(Amounts {
                grain: 0.5,
                mottle: 0.5,
            }),
            person: true,
            threads: 0,
        };
        let result = run(
            engine.as_ref(),
            &spec,
            &input,
            folder.path(),
            2,
            &|| false,
            &|_| {},
        )
        .unwrap();
        assert_eq!(result.device.as_deref(), Some("cpu"));
        let written =
            crate::remote_work::rc_astro::read_image(&folder.path().join(PROCESSED)).unwrap();
        assert_eq!(written.data[0], 0.5);
        assert_eq!(written.data[3], 2.0);
        assert!(written.data[2].is_nan());

        // Another machine's model never runs under this identity.
        let other = StepSpec {
            version: testing::identity("noise-v2").version(),
            ..spec
        };
        assert!(run(
            engine.as_ref(),
            &other,
            &input,
            folder.path(),
            1,
            &|| false,
            &|_| {}
        )
        .is_err());
    }

    #[test]
    fn the_sharpen_model_s_task_carries_its_settings_and_runs_its_model() {
        use crate::remote_work::steps::StepRunner;
        let folder = tempfile::tempdir().unwrap();
        let input = folder.path().join(INPUT);
        let image = LinearImage::new(2, 1, 1, vec![1.0, 4.0]).unwrap();
        crate::remote_work::rc_astro::write_image(&input, &image).unwrap();
        let engine = testing::FixedEngine::with(&["noise-v1", "sharpen-v1"]);
        let schema = testing::identity("sharpen-v1").schema();
        // The server plans the step with the schema: a setting the step
        // leaves out is the model's card's.
        let request = ExternalToolRequest {
            tool: SHARPEN_TOOL.into(),
            parameters: vec![(
                "hold_noise".into(),
                seiza_stacking::ExternalParameterValue::Float(1.0),
            )],
            device: None,
        };
        let payload = SeizaModelEngine(Model::Sharpen)
            .payload(&schema, &request, &[], true, 3)
            .unwrap();
        assert_eq!(payload["version"], schema.cli_version);
        assert_eq!(payload["sharpen"]["stars"], 0.5);
        assert_eq!(payload["sharpen"]["hold_noise"], 1.0);
        assert!(payload.get("amounts").is_none(), "{payload}");
        let spec: StepSpec = serde_json::from_value(payload).unwrap();
        assert_eq!(spec.settings.kind(), Model::Sharpen);
        let result = run(
            engine.as_ref(),
            &spec,
            &input,
            folder.path(),
            2,
            &|| false,
            &|_| {},
        )
        .unwrap();
        assert_eq!(result.device.as_deref(), Some("cpu"));
        let written =
            crate::remote_work::rc_astro::read_image(&folder.path().join(PROCESSED)).unwrap();
        // The stand-in multiplies by the stars' share.
        assert_eq!(written.data, [0.5, 2.0]);
        // A machine without the sharpen model fails the task.
        let noise_only = testing::FixedEngine::new("noise-v1");
        let refused = run(
            noise_only.as_ref(),
            &spec,
            &input,
            folder.path(),
            1,
            &|| false,
            &|_| {},
        )
        .unwrap_err();
        assert_eq!(refused, SHARPEN_MODEL_MISSING);
        // The chain fills an image's holes for the sharpen model, and
        // leaves them to the noise model.
        assert!(!SeizaModelEngine(Model::Sharpen).reads_holes());
        assert!(SeizaModelEngine(Model::Noise).reads_holes());
    }

    #[test]
    fn a_noise_model_task_is_written_as_it_was_before_the_sharpen_model() {
        use crate::remote_work::steps::StepRunner;
        let schema = testing::identity("noise-v1").schema();
        let request = ExternalToolRequest {
            tool: TOOL.into(),
            parameters: Vec::new(),
            device: None,
        };
        let payload = SeizaModelEngine(Model::Noise)
            .payload(&schema, &request, &[], false, 0)
            .unwrap();
        let mut fields: Vec<&str> = payload
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort();
        assert_eq!(fields, ["amounts", "person", "threads", "version"]);
        // A task from a server older than the sharpen model reads as a
        // noise model task.
        let old = serde_json::json!({
            "version": "v",
            "amounts": { "grain": 0.25, "mottle": 0.5 },
        });
        let spec: StepSpec = serde_json::from_value(old).unwrap();
        assert_eq!(
            spec.settings,
            Settings::Noise(Amounts {
                grain: 0.25,
                mottle: 0.5
            })
        );
    }

    /// A real run of each installed model through the worker task, for a
    /// computer that has the downloads: set `PSF_GUARD_NOISE_MODEL_DIR` to
    /// their folder and `PSF_GUARD_NOISE_MODEL_REAL_INPUT` to a linear
    /// stack, then run
    /// `cargo test the_real_models -- --ignored --nocapture`.
    /// `PSF_GUARD_NOISE_MODEL_REAL_OUTPUT` names a folder to keep each
    /// model's result in.
    #[test]
    #[ignore = "needs ONNX Runtime, a model and a real stack"]
    fn the_real_models_process_a_real_stack() {
        use crate::remote_work::steps::StepRunner;
        let input = PathBuf::from(
            std::env::var_os("PSF_GUARD_NOISE_MODEL_REAL_INPUT")
                .expect("set PSF_GUARD_NOISE_MODEL_REAL_INPUT to a linear stack"),
        );
        let engine = SeizaEngine::new(Config::new(None, true));
        let before = crate::remote_work::rc_astro::read_image(&input).unwrap();
        // The noise as the spread of each pixel's difference from its
        // right-hand neighbour.
        let spread = |image: &LinearImage| {
            let mut differences: Vec<f32> = image
                .data
                .chunks_exact(image.channels)
                .zip(image.data.chunks_exact(image.channels).skip(1))
                .step_by(97)
                .map(|(left, right)| (left[0] - right[0]).abs())
                .filter(|difference| difference.is_finite())
                .collect();
            differences.sort_by(f32::total_cmp);
            differences[differences.len() / 2]
        };
        let brightest = |image: &LinearImage| {
            image
                .data
                .iter()
                .copied()
                .filter(|sample| sample.is_finite())
                .fold(f32::MIN, f32::max)
        };
        struct Quiet;
        impl crate::remote_work::TaskReport for Quiet {
            fn fraction(&mut self, _: f32) {}
            fn event(&mut self, _: serde_json::Value) {}
        }
        let mut ran = 0;
        for model in Model::IN_PSF_GUARD {
            let identity = match engine.identity(model) {
                Ok(identity) => identity,
                Err(why) => {
                    println!("{}: not run ({why})", model.name());
                    continue;
                }
            };
            println!("runs {}", display_version(&identity.version()));
            let folder = tempfile::tempdir().unwrap();
            let task_input = folder.path().join(INPUT);
            crate::remote_work::rc_astro::write_image(&task_input, &before).unwrap();
            // The task as the server makes it, with the schema's defaults.
            let request = ExternalToolRequest {
                tool: model.tool().into(),
                parameters: Vec::new(),
                device: None,
            };
            let payload = SeizaModelEngine(model)
                .payload(&identity.schema(), &request, &[], true, 0)
                .unwrap();
            let started = std::time::Instant::now();
            crate::remote_work::execute(
                crate::remote_work::protocol::TaskKind::ProcessingStep,
                serde_json::to_value(crate::remote_work::steps::StepSpec {
                    category: crate::remote_work::steps::category_of(model.tool()).unwrap(),
                    provider: model.tool().into(),
                    payload,
                })
                .unwrap(),
                folder.path(),
                crate::remote_work::steps::RunContext {
                    inputs: &std::collections::BTreeMap::from([(INPUT.to_string(), task_input)]),
                    output_dir: folder.path(),
                    tools: &crate::remote_work::LocalTools {
                        seiza_models: Some(engine.clone()),
                        slots: 1,
                        ..Default::default()
                    },
                    stop: &psf_stacking::concurrency::Stop::new(),
                    report: &mut Quiet,
                },
            )
            .unwrap();
            let after =
                crate::remote_work::rc_astro::read_image(&folder.path().join(PROCESSED)).unwrap();
            println!(
                "{}: {}×{}×{} in {:.1} s; median neighbour difference {} before, {} after; \
                 brightest sample {} before, {} after",
                model.name(),
                before.width,
                before.height,
                before.channels,
                started.elapsed().as_secs_f64(),
                spread(&before),
                spread(&after),
                brightest(&before),
                brightest(&after)
            );
            assert_eq!(
                (after.width, after.height, after.channels),
                (before.width, before.height, before.channels)
            );
            match model {
                Model::Noise => assert!(spread(&after) < spread(&before)),
                // A star made narrower is brighter at its middle.
                Model::Sharpen => assert!(brightest(&after) > brightest(&before)),
                Model::Starless => unreachable!("a worker does not run the star removal model"),
            }
            if let Some(keep) = std::env::var_os("PSF_GUARD_NOISE_MODEL_REAL_OUTPUT") {
                let kept = PathBuf::from(keep).join(format!("{}.fits", model.tool()));
                std::fs::copy(folder.path().join(PROCESSED), kept).unwrap();
            }
            ran += 1;
        }
        assert!(ran > 0, "neither model is installed");
    }
}
