//! Seiza's learned noise model over one image, as a worker task.
//!
//! The model is a step of the processing chain beside the RC-Astro tools:
//! it runs after sharpening and before star removal, and needs no RC-Astro
//! license. The server writes the image to `input.fits` and sends which
//! model the step runs and how much of the noise to remove. The worker runs
//! the model and writes `processed.fits`.
//!
//! `seiza-model` links nothing native. It runs the model through ONNX
//! Runtime, which is opened at run time from a library on disk. PSF Guard
//! never fetches the library or the model by itself: a person downloads them
//! (see [`install`]), or gives the path of an ONNX Runtime they installed.
//! Until both are present the step is not offered.
//!
//! The model itself, where its downloads are found and what identifies a
//! run are in `psf_studio_core::noise_model`, which PSF Studio runs too;
//! this module re-exports them at the paths PSF Guard has always used.

pub use psf_studio_core::noise_model::install;

use std::path::Path;

pub use psf_studio_core::noise_model::{
    default_folder, display_version, Amounts, BackendLine, Config, Engine, Identity, Installed,
    SeizaEngine, FOLDER_VARIABLE, GRAIN, LIBRARY_FILE, MODEL_MISSING, MOTTLE, NAME,
    RUNTIME_MISSING, TOOL,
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
    pub amounts: Amounts,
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

/// Seiza's noise model as a provider of processing steps.
pub struct SeizaNoiseEngine;

impl super::steps::StepRunner for SeizaNoiseEngine {
    fn offers(&self, tools: &super::LocalTools) -> (Vec<ExternalToolSchema>, Option<String>) {
        // What is missing is not a problem to report: the model is an
        // optional download.
        let schema = tools
            .noise_model
            .as_ref()
            .and_then(|engine| engine.identity().ok())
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
            amounts: Amounts::from_request(request)?,
            person,
            threads,
        })
        .map_err(|error| error.to_string())
    }

    fn outputs(&self) -> Vec<(String, bool)> {
        vec![(PROCESSED.into(), true)]
    }

    /// Seiza's model keeps the image's holes from the network itself, as
    /// the model's card asks.
    fn reads_holes(&self) -> bool {
        true
    }

    fn run(
        &self,
        payload: serde_json::Value,
        context: super::steps::RunContext<'_>,
    ) -> Result<serde_json::Value, String> {
        let spec: StepSpec = serde_json::from_value(payload)
            .map_err(|error| format!("The noise model task could not be read: {error}"))?;
        let tools = context.tools;
        let engine = tools
            .noise_model
            .as_ref()
            .ok_or_else(|| "The noise model is not installed on this worker".to_string())?;
        let input = context
            .inputs
            .get(INPUT)
            .ok_or_else(|| "The noise model task has no input image".to_string())?;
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
                threads: (crate::concurrency::logical_cores() / tools.slots.max(1)).max(1),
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
        (NOT_INSTALLED, super::steps::Remedy::DownloadNoiseModel)
    }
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
    let here = engine.identity()?;
    if here.version() != spec.version {
        return Err(format!(
            "This machine runs {}, not the {} the step was planned with. Apply the processing again",
            display_version(&here.version()),
            display_version(&spec.version),
        ));
    }
    let image = super::rc_astro::read_image(input)?;
    // Seiza does its own parallel work in the calling thread's pool.
    let pool = crate::concurrency::ComputePool::take("noise-model", threads)
        .map_err(|error| format!("The noise model could not start its threads: {error}"))?;
    let processed = pool.install(|| engine.denoise(&here, &image, spec.amounts, stop, progress))?;
    super::rc_astro::write_image(&output_dir.join(PROCESSED), &processed)?;
    Ok(StepResult {
        device: Some(here.backend),
        warnings: Vec::new(),
    })
}

/// A stand-in for tests, which have no ONNX Runtime: it "removes noise" by
/// moving each pixel toward zero by the grain amount.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use seiza_stacking::LinearImage;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    pub(crate) struct FixedEngine {
        pub identity: Result<Identity, String>,
        pub runs: AtomicUsize,
        /// The size of the pool the last run was given.
        pub threads: AtomicUsize,
    }

    impl FixedEngine {
        pub(crate) fn new(model: &str) -> Arc<Self> {
            Arc::new(Self {
                identity: Ok(identity(model)),
                runs: AtomicUsize::new(0),
                threads: AtomicUsize::new(0),
            })
        }

        pub(crate) fn missing(problem: &str) -> Arc<Self> {
            Arc::new(Self {
                identity: Err(problem.into()),
                runs: AtomicUsize::new(0),
                threads: AtomicUsize::new(0),
            })
        }
    }

    pub(crate) fn identity(model: &str) -> Identity {
        Identity {
            model: model.into(),
            card_sha256: "c".repeat(64),
            output_version: "0.1.0".into(),
            backend: "cpu".into(),
            precision: "f32".into(),
            runtime: "1.31.1".into(),
        }
    }

    impl Engine for FixedEngine {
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
            self.runs.fetch_add(1, Ordering::SeqCst);
            self.threads
                .store(rayon::current_num_threads(), Ordering::SeqCst);
            progress(1.0);
            let mut output = image.clone();
            for sample in &mut output.data {
                *sample *= 1.0 - amounts.grain;
            }
            Ok(output)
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
            amounts: Amounts {
                grain: 0.5,
                mottle: 0.5,
            },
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

    /// A real run through the worker task, for a computer that has the
    /// downloads: set `PSF_GUARD_NOISE_MODEL_DIR` to their folder and
    /// `PSF_GUARD_NOISE_MODEL_REAL_INPUT` to a linear stack, then run
    /// `cargo test the_real_model -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs ONNX Runtime, the model and a real stack"]
    fn the_real_model_denoises_a_real_stack() {
        let input = PathBuf::from(
            std::env::var_os("PSF_GUARD_NOISE_MODEL_REAL_INPUT")
                .expect("set PSF_GUARD_NOISE_MODEL_REAL_INPUT to a linear stack"),
        );
        let engine = SeizaEngine::new(Config::new(None, true));
        let identity = engine.identity().unwrap();
        println!("runs {}", display_version(&identity.version()));
        let folder = tempfile::tempdir().unwrap();
        let before = crate::remote_work::rc_astro::read_image(&input).unwrap();
        let task_input = folder.path().join(INPUT);
        crate::remote_work::rc_astro::write_image(&task_input, &before).unwrap();
        let spec = StepSpec {
            version: identity.version(),
            amounts: Amounts {
                grain: 0.7,
                mottle: 0.9,
            },
            person: true,
            threads: 0,
        };
        struct Quiet;
        impl crate::remote_work::TaskReport for Quiet {
            fn fraction(&mut self, _: f32) {}
            fn event(&mut self, _: serde_json::Value) {}
        }
        let started = std::time::Instant::now();
        crate::remote_work::execute(
            crate::remote_work::protocol::TaskKind::ProcessingStep,
            serde_json::to_value(crate::remote_work::steps::StepSpec {
                category: crate::remote_work::steps::Category::Denoise,
                provider: TOOL.into(),
                payload: serde_json::to_value(&spec).unwrap(),
            })
            .unwrap(),
            &std::collections::BTreeMap::from([(INPUT.to_string(), task_input)]),
            folder.path(),
            folder.path(),
            &crate::remote_work::LocalTools {
                noise_model: Some(engine),
                slots: 1,
                ..Default::default()
            },
            &crate::concurrency::Stop::new(),
            &mut Quiet,
        )
        .unwrap();
        println!(
            "{}×{}×{} in {:.1} s",
            before.width,
            before.height,
            before.channels,
            started.elapsed().as_secs_f64()
        );
        let after =
            crate::remote_work::rc_astro::read_image(&folder.path().join(PROCESSED)).unwrap();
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
        let (noise_before, noise_after) = (spread(&before), spread(&after));
        println!("median neighbour difference {noise_before} before, {noise_after} after");
        assert_eq!(
            (after.width, after.height, after.channels),
            (before.width, before.height, before.channels)
        );
        assert!(noise_after < noise_before);
        if let Some(keep) = std::env::var_os("PSF_GUARD_NOISE_MODEL_REAL_OUTPUT") {
            std::fs::copy(folder.path().join(PROCESSED), keep).unwrap();
        }
    }
}
