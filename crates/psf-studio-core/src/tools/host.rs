//! What offers and runs the processing tools, and the three things done on
//! one: a store's preparation runs a document's tools, a person is shown
//! the list of tools, and one tool runs on one image.
//!
//! A [`ToolHost`] is PSF Guard's workers, or [`LocalHost`]: the tools on
//! this computer, which PSF Studio uses. `LocalHost` runs RC-Astro's tools
//! through Seiza's `RcAstroCli`, and any other provider through a
//! [`ToolEngine`] registered with it.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, bail, Context, Result};
/// The signal that stops a tool in hand: made from a function that says
/// whether a person stopped the run.
pub use seiza_stacking::CancelSignal;

/// The error of work that a person stopped, in words. What renders a
/// picture and what runs a tool on it both end with this, so whoever
/// started them tells a stop from a failure by one test.
pub const STOPPED: &str = "it was stopped";
use seiza_stacking::RcAstroCli;
/// What a [`ToolHost`]'s methods take and give, so a crate that offers a
/// host names them without depending on Seiza's stacking crate itself.
pub use seiza_stacking::{
    ExternalToolRequest, ExternalToolSchema, LinearImage, ProcessedStackImage,
};

use super::chain::{
    apply_chain, keep_linear_stars, normalize_against_schemas, rc_astro_chain_ids, ChainSteps,
    ProcessingChain, ProcessingStep, RcAstroOutcome, StepImages, StepRun,
};
use super::deconvolution::ChannelDeconvolution;
use super::steps::{self, Category, Engine};
use crate::channels::{tool_passes, ChainResult, ChainRun, LinearTools, Pass};
use crate::star_parts::StarParts;

/// What offers and runs processing steps.
pub trait ToolHost {
    /// The schema a provider's step runs with, or why it cannot run, in
    /// words for a person.
    fn schema(&self, provider: &str) -> Result<ExternalToolSchema, String>;

    /// Whether the provider reads an image with its uncovered pixels left
    /// as they are.
    fn reads_holes(&self, provider: &str) -> bool;

    /// What ran a step that is not an RC-Astro tool, for the step's report.
    fn version(&self, provider: &str, schema: &ExternalToolSchema) -> String;

    /// Runs one step over `image`. `cancel` stops it. `progress` is told
    /// how much is done and, when another machine runs it, which.
    fn run(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        cancel: Option<&CancelSignal>,
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<ProcessedStackImage, String>;

    /// [`Self::run`], with the parts a star removal kept apart from the
    /// stars. A host whose tools keep none need not write it.
    fn run_with_parts(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        cancel: Option<&CancelSignal>,
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<StepImages, String> {
        self.run(schema, request, image, headers, cancel, progress)
            .map(StepImages::from)
    }
}

/// A chain of processing tools, ready to run on one image: the tools in
/// their order with their settings filled in, each tool's schema, and one
/// cache id per step.
pub struct ToolChain {
    pub config: ProcessingChain,
    pub schemas: Vec<(String, ExternalToolSchema)>,
    pub ids: Vec<String>,
}

impl ToolChain {
    /// The chain as [`apply_chain`] runs it, with its results kept below
    /// `cache`.
    pub fn kept_in<'a>(&'a self, cache: &'a Path) -> ChainSteps<'a> {
        ChainSteps {
            stack_root: cache,
            chain_ids: &self.ids,
            config: &self.config,
            schemas: &self.schemas,
        }
    }

    /// Resolves a chain against the tools `host` offers. `scope`, `source`
    /// and `revision` say which image the chain runs on, so the cache keeps
    /// one result per image and per setting. `deconvolution` is the
    /// identity of a deconvolution that runs before the chain, if one does,
    /// so the chain's results follow its settings.
    ///
    /// A star removal always saves the stars it removes, linear, so a
    /// picture can add them back as a layer of their own.
    ///
    /// Refuses a chain with a tool the host does not offer.
    pub fn resolve<H: ToolHost + ?Sized>(
        host: &H,
        config: &ProcessingChain,
        scope: &str,
        source: &str,
        revision: &str,
        deconvolution: Option<&str>,
    ) -> Result<Self, String> {
        let schemas: Vec<(String, ExternalToolSchema)> = config
            .ordered()
            .into_iter()
            .map(|step| {
                host.schema(&step.provider)
                    .map(|schema| (step.provider.clone(), schema))
            })
            .collect::<Result<_, _>>()?;
        let mut config = config.clone();
        for step in &mut config.steps {
            if step.category() == Some(Category::StarRemoval)
                && let Some((_, schema)) = schemas.iter().find(|(tool, _)| *tool == step.provider)
            {
                keep_linear_stars(step, schema)?;
            }
        }
        let config = normalize_against_schemas(&config, &schemas)?;
        let ids = rc_astro_chain_ids(scope, source, revision, &config, &schemas, deconvolution)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            config,
            schemas,
            ids,
        })
    }
}

/// One host's steps, as a chain runs them.
struct HostRun<'a, H: ToolHost + ?Sized> {
    host: &'a H,
    cancel: Option<&'a CancelSignal>,
}

impl<H: ToolHost + ?Sized> StepRun for HostRun<'_, H> {
    fn reads_holes(&self, provider: &str) -> bool {
        self.host.reads_holes(provider)
    }

    fn version(&self, provider: &str, schema: &ExternalToolSchema) -> String {
        self.host.version(provider, schema)
    }

    fn run(
        &mut self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<ProcessedStackImage, String> {
        self.host
            .run(schema, request, image, headers, self.cancel, progress)
    }

    fn run_with_parts(
        &mut self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<StepImages, String> {
        self.host
            .run_with_parts(schema, request, image, headers, self.cancel, progress)
    }
}

/// Runs a chain of processing tools on one linear image, on `host`.
///
/// Each step's result is kept under `cache`, so a chain that ran before
/// returns at once, and a chain that grew by one tool runs only that tool.
/// `observe` hears the tool running and how far the chain has got, from 0
/// to 1. `cancel` stops the tool in hand, and no later tool starts.
///
/// Returns the processed image, and the stars when star removal kept them.
pub fn run_tool_chain<H: ToolHost + ?Sized>(
    host: &H,
    cache: &Path,
    chain: &ToolChain,
    image: &LinearImage,
    headers: &[(String, seiza_fits::HeaderValue)],
    cancel: Option<&CancelSignal>,
    observe: &mut dyn FnMut(&str, f32),
) -> Result<RcAstroOutcome, String> {
    apply_chain(
        chain.kept_in(cache),
        image,
        headers,
        observe,
        &mut || match cancel {
            Some(cancel) if cancel.is_cancelled() => Err(STOPPED.to_string()),
            _ => Ok(()),
        },
        &mut HostRun { host, cancel },
    )
}

/// `chain` with `tool` after it, when one chain can run them all: each
/// tool does something later in a chain's order than the one before it,
/// as a chain runs its tools in that order.
pub fn extend_chain(
    chain: &[ProcessingStep],
    tool: &ProcessingStep,
) -> Option<Vec<ProcessingStep>> {
    let rank = |step: &ProcessingStep| {
        step.category()
            .and_then(|category| Category::ALL.iter().position(|other| *other == category))
    };
    let fits = match chain.last() {
        None => true,
        Some(last) => matches!((rank(last), rank(tool)), (Some(a), Some(b)) if b > a),
    };
    fits.then(|| {
        let mut chain = chain.to_vec();
        chain.push(tool.clone());
        chain
    })
}

/// Runs a document's tools and deconvolutions on a host while a store is
/// prepared, and keeps each result under `cache`.
pub struct HostTools<'a, H: ToolHost + ?Sized> {
    pub host: &'a H,
    /// Where each step's result is kept, so a repeat run is fast.
    pub cache: &'a Path,
    /// Stops the tool in hand, when a person stops the run.
    pub cancel: Option<&'a CancelSignal>,
}

/// The tools of a store's preparation, run on this computer.
pub type LocalTools<'a> = HostTools<'a, LocalHost>;

impl<H: ToolHost + ?Sized> LinearTools for HostTools<'_, H> {
    type Tool = ProcessingStep;

    fn extend_chain(
        &self,
        chain: &[ProcessingStep],
        tool: &ProcessingStep,
    ) -> Option<Vec<ProcessingStep>> {
        extend_chain(chain, tool)
    }

    fn name(&self, tool: &ProcessingStep) -> String {
        tool.provider.clone()
    }

    fn run_chain(
        &self,
        run: &ChainRun<'_, ProcessingStep>,
        progress: &dyn Fn(&str, f32),
    ) -> Result<ChainResult> {
        let resolved = ToolChain::resolve(
            self.host,
            &ProcessingChain {
                steps: run.chain.to_vec(),
            },
            "studio",
            run.source,
            run.revision,
            run.deconvolution,
        )
        .map_err(|error| anyhow!(error))?;
        let outcome = run_tool_chain(
            self.host,
            self.cache,
            &resolved,
            run.image,
            run.headers,
            self.cancel,
            &mut |label, fraction| progress(label, fraction),
        )
        .map_err(|error| anyhow!(error))?;
        Ok(ChainResult {
            image: outcome.image,
            stars: outcome.stars,
            parts: outcome.parts,
            ids: resolved.ids,
        })
    }

    fn deconvolve(
        &self,
        config: seiza_deconvolution::DeconvolutionConfig,
        source: &str,
        revision: &str,
        frame: &seiza_stacking::FitsFrame,
    ) -> Result<(LinearImage, String)> {
        let deconvolution = ChannelDeconvolution::resolve(config, "studio", source, revision)
            .map_err(|error| anyhow!(error))?;
        let (restored, _) = deconvolution
            .apply(self.cache, frame)
            .map_err(|error| anyhow!(error))?;
        Ok((restored, deconvolution.id))
    }
}

/// Every provider with its settings, as a host offers it now: what PSF
/// Studio shows a person to choose from, and what `psf-guard studio-tools`
/// prints. A provider that cannot run has no schema and says why.
pub fn list_tools<H: ToolHost + ?Sized>(host: &H) -> Vec<serde_json::Value> {
    steps::PROVIDERS
        .iter()
        .map(|provider| {
            let (schema, unavailable) = match host.schema(provider.key) {
                Ok(schema) => (Some(schema), None),
                Err(why) => (None, Some(why)),
            };
            serde_json::json!({
                "key": provider.key,
                "category": provider.category,
                "name": provider.name,
                "schema": schema,
                "unavailable": unavailable,
            })
        })
        .collect()
}

/// One processing tool to run on one image.
pub struct ToolRun<'a> {
    /// The image: a FITS file of one channel or three.
    pub input: &'a Path,
    /// The tool, as one step of a tool chain.
    pub tool: ProcessingStep,
    /// Where the result is written, as a 32-bit FITS file.
    pub output: &'a Path,
    /// Where the stars a star removal took out are written, if it kept any.
    pub stars: Option<&'a Path>,
    /// Where each run's result is kept, so a repeat run is fast.
    pub cache: &'a Path,
    /// Whether the tool runs a second time on the image shifted by half a
    /// tile, and the two results are averaged.
    pub shifted: bool,
}

/// What [`run_tool`] wrote.
pub struct ToolRan {
    /// Whether a stars image was written.
    pub stars: bool,
}

/// Runs one processing tool on an image PSF Studio rendered, such as one
/// layer or the picture at a step, and writes its result. The result is
/// kept by the image's content and the tool's settings, so the same run
/// again reads it. `progress` hears the tool's name, with ", shifted" for a
/// shifted pass, and how far it has got, from 0 to 1. `cancel` stops it.
pub fn run_tool<H: ToolHost + ?Sized>(
    host: &H,
    run: &ToolRun<'_>,
    progress: &dyn Fn(&str, f32),
    cancel: Option<&CancelSignal>,
) -> Result<ToolRan> {
    use sha2::{Digest, Sha256};
    let bytes =
        std::fs::read(run.input).with_context(|| format!("reading {}", run.input.display()))?;
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    drop(bytes);
    let mut frame = crate::image_io::open_linear_frame(run.input)
        .with_context(|| format!("reading {}", run.input.display()))?;
    // The tools clip at 1. An image of an HDR picture reaches above it, so
    // it goes to them scaled into 0 to 1 by its brightest sample, and comes
    // back at its own scale.
    let brightest = frame
        .image
        .data
        .iter()
        .copied()
        .filter(|value| value.is_finite())
        .fold(0.0_f32, f32::max);
    let scale = brightest.max(1.0);
    if scale > 1.0 {
        for sample in &mut frame.image.data {
            *sample /= scale;
        }
    }
    let digest = format!("{digest}:unit");
    let chain = ProcessingChain {
        steps: vec![run.tool.clone()],
    };
    std::fs::create_dir_all(run.cache)?;
    let pass = |image: &LinearImage, revision: &str, label: &str| -> Result<RcAstroOutcome> {
        let resolved = ToolChain::resolve(host, &chain, "studio", "picture", revision, None)
            .map_err(anyhow::Error::msg)?;
        run_tool_chain(
            host,
            run.cache,
            &resolved,
            image,
            &frame.headers,
            cancel,
            &mut |tool, fraction| progress(&format!("{tool}{label}"), fraction),
        )
        .map_err(anyhow::Error::msg)
    };
    let mut result = None;
    let made = tool_passes(&frame.image, run.shifted, &mut |image, suffix| {
        let made = match suffix {
            None => pass(image, &digest, "")?,
            Some(suffix) => pass(image, &format!("{digest}:{suffix}"), ", shifted")?,
        };
        if suffix.is_none() {
            result = Some(made.result);
        }
        Ok(Pass {
            image: made.image,
            stars: made.stars,
            parts: made.parts,
        })
    })?;
    // A tool that runs after the stretch keeps no part apart from the
    // stars: the star removal model, which can, reads linear images only.
    let mut outcome = RcAstroOutcome {
        image: made.image,
        stars: made.stars,
        parts: StarParts::default(),
        result: result.context("the tool ran")?,
    };
    if scale > 1.0 {
        for image in std::iter::once(&mut outcome.image).chain(outcome.stars.as_mut()) {
            for sample in &mut image.data {
                *sample *= scale;
            }
        }
    }
    let write = |path: &Path, image: &LinearImage| -> Result<()> {
        let data = match image.channels {
            1 => seiza_fits::F32ImageData::Mono(&image.data),
            3 => seiza_fits::F32ImageData::RgbInterleaved(&image.data),
            other => bail!("a tool gave {other} channels"),
        };
        let partial = path.with_extension(format!("{}.partial.fits", super::temporary_tag()));
        let written = seiza_fits::write_f32_image(&partial, image.width, image.height, data, &[])
            .map_err(|error| anyhow!("writing {}: {error}", path.display()))
            .and_then(|()| std::fs::rename(&partial, path).map_err(anyhow::Error::from));
        if written.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        written
    };
    // The stars first: the result's file is how a reader knows the run is
    // complete, stars and all.
    if let (Some(path), Some(stars)) = (run.stars, &outcome.stars) {
        write(path, stars)?;
    }
    write(run.output, &outcome.image)?;
    Ok(ToolRan {
        stars: outcome.stars.is_some(),
    })
}

/// What runs the steps of providers that are not RC-Astro's tools on this
/// computer, such as one of Seiza's models. A [`LocalHost`] asks the engine
/// registered for a provider in place of rc-astro.
pub trait ToolEngine: Send + Sync {
    /// The keys of the providers this engine runs, as
    /// [`steps::PROVIDERS`] lists them.
    fn providers(&self) -> Vec<&'static str>;

    /// The schema a provider's step runs with now, or why it cannot run on
    /// this computer, in words for a person.
    fn schema(&self, provider: &str) -> Result<ExternalToolSchema, String>;

    /// Whether the engine reads an image with its uncovered pixels left as
    /// they are. Otherwise the chain fills them before the run.
    fn reads_holes(&self) -> bool {
        false
    }

    /// What ran a step, for its report, from the schema it ran with.
    fn version(&self, schema: &ExternalToolSchema) -> String {
        schema.cli_version.clone()
    }

    /// Runs one step over `image`. `stopped` says whether a person stopped
    /// the run; `progress` is told how much is done, from 0 to 1. Both may
    /// be called from the engine's own threads.
    fn run(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        stopped: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<ProcessedStackImage, String>;

    /// [`Self::run`], with the parts a star removal kept apart from the
    /// stars. An engine that keeps none need not write it.
    fn run_with_parts(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        stopped: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<StepImages, String> {
        self.run(schema, request, image, headers, stopped, progress)
            .map(StepImages::from)
    }
}

/// One of Seiza's models as an engine a [`LocalHost`] runs: its one tool,
/// with the schema and the reasons the model gives.
#[cfg(feature = "noise-model")]
impl ToolEngine for crate::noise_model::ModelTool {
    fn providers(&self) -> Vec<&'static str> {
        vec![self.tool().key]
    }

    fn schema(&self, provider: &str) -> Result<ExternalToolSchema, String> {
        self.tool_schema(provider)
    }

    /// The noise model keeps the image's holes from the network itself.
    /// The other models' cards have no such guard, so the chain fills the
    /// holes before they run.
    fn reads_holes(&self) -> bool {
        self.model() == crate::noise_model::Model::Noise
    }

    fn run(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        stopped: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<ProcessedStackImage, String> {
        self.run_with_parts(schema, request, image, headers, stopped, progress)
            .map(|images| images.processed)
    }

    fn run_with_parts(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        stopped: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(f32) + Sync),
    ) -> Result<StepImages, String> {
        // The schema's version is the model the step was planned with: a
        // result is kept under it, so another model must not write it.
        let planned = Some(schema.cli_version.as_str());
        if self.model() == crate::noise_model::Model::Starless {
            let removed = self.remove_stars(request, planned, image, headers, progress, stopped)?;
            return Ok(StepImages {
                processed: ProcessedStackImage {
                    image: removed.starless,
                    stars: Some(removed.stars),
                    device: None,
                    warnings: removed.notes,
                },
                parts: removed.parts,
            });
        }
        let image = self.run_request(request, planned, image, progress, stopped)?;
        Ok(ProcessedStackImage {
            image,
            stars: None,
            device: None,
            warnings: Vec::new(),
        }
        .into())
    }
}

/// What rc-astro on this computer offers: each tool's schema, and the last
/// problem reading one.
type Probed = (Vec<ExternalToolSchema>, Option<String>);

/// The processing tools on this computer: RC-Astro's, through the
/// `rc-astro` program, and the engines registered with it.
pub struct LocalHost {
    rc_astro: Option<RcAstroCli>,
    /// What rc-astro offered when it was last asked. Asking starts a
    /// process per tool, so the answer is kept until [`Self::refresh`].
    probed: Mutex<Option<Probed>>,
    engines: Vec<Box<dyn ToolEngine>>,
}

impl LocalHost {
    /// The tools on this computer. rc-astro is looked for as
    /// [`super::rc_astro_program::locate`] does, and GraXpert as
    /// [`super::graxpert::locate`] does; `identity` is how the program
    /// identifies itself to rc-astro, such as `psf-studio-0.15.0`.
    pub fn new(identity: &str) -> Self {
        Self::with_rc_astro(super::rc_astro_program::locate(None, identity))
            .with_engine(Box::new(super::graxpert::GraXpertTool::found()))
    }

    /// The tools of one rc-astro program, or of none.
    pub fn with_rc_astro(rc_astro: Option<RcAstroCli>) -> Self {
        Self {
            rc_astro,
            probed: Mutex::new(None),
            engines: Vec::new(),
        }
    }

    /// Adds an engine: its providers run through it from now on.
    pub fn with_engine(mut self, engine: Box<dyn ToolEngine>) -> Self {
        self.engines.push(engine);
        self
    }

    /// Where rc-astro was found, if it was.
    pub fn rc_astro(&self) -> Option<&Path> {
        self.rc_astro.as_ref().map(RcAstroCli::executable)
    }

    /// Forgets what rc-astro offered, so the next question asks it again:
    /// after a person installs a tool or a license.
    pub fn refresh(&self) {
        *self.probed.lock().expect("probed tools") = None;
    }

    fn engine_for(&self, provider: &str) -> Option<&dyn ToolEngine> {
        self.engines
            .iter()
            .find(|engine| engine.providers().contains(&provider))
            .map(|engine| &**engine)
    }

    /// What rc-astro offers, asked once.
    fn probed(&self, cli: &RcAstroCli) -> Probed {
        self.probed
            .lock()
            .expect("probed tools")
            .get_or_insert_with(|| super::rc_astro_program::probe(cli))
            .clone()
    }
}

/// Why an RC-Astro tool cannot run when the program is not on this
/// computer.
fn rc_astro_not_installed() -> String {
    format!(
        "RC-Astro's rc-astro program was not found on this computer. Install RC-Astro's \
         command-line tools, or set PSF_GUARD_RC_ASTRO to the program. Looked in: {}",
        super::rc_astro_program::searched_places()
    )
}

impl ToolHost for LocalHost {
    fn schema(&self, provider: &str) -> Result<ExternalToolSchema, String> {
        let known = steps::provider(provider)
            .ok_or_else(|| format!("unknown processing step {provider:?}"))?;
        if let Some(engine) = self.engine_for(provider) {
            return engine.schema(provider);
        }
        match known.engine {
            Engine::RcAstro => {
                let cli = self.rc_astro.as_ref().ok_or_else(rc_astro_not_installed)?;
                let (schemas, problem) = self.probed(cli);
                let schema = schemas
                    .into_iter()
                    .find(|schema| schema.key == provider)
                    .ok_or_else(|| match problem {
                        Some(problem) => {
                            format!("rc-astro did not describe {}: {problem}", known.name)
                        }
                        None => format!("rc-astro did not describe {}", known.name),
                    })?;
                if schema.licensed {
                    Ok(schema)
                } else {
                    Err(format!(
                        "{} is not licensed on this computer{}",
                        schema.name,
                        schema
                            .license_message
                            .as_deref()
                            .map(|line| format!(" ({line})"))
                            .unwrap_or_default()
                    ))
                }
            }
            Engine::SeizaNoiseModel | Engine::SeizaSharpenModel | Engine::SeizaStarlessModel => {
                Err(format!("{} does not run in this program yet", known.name))
            }
            // A host made without GraXpert's engine has no GraXpert.
            Engine::GraXpert => Err(super::graxpert::not_installed()),
        }
    }

    fn reads_holes(&self, provider: &str) -> bool {
        self.engine_for(provider)
            .is_some_and(|engine| engine.reads_holes())
    }

    fn version(&self, provider: &str, schema: &ExternalToolSchema) -> String {
        match self.engine_for(provider) {
            Some(engine) => engine.version(schema),
            None => schema.cli_version.clone(),
        }
    }

    fn run(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        cancel: Option<&CancelSignal>,
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<ProcessedStackImage, String> {
        self.run_with_parts(schema, request, image, headers, cancel, progress)
            .map(|images| images.processed)
    }

    fn run_with_parts(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        cancel: Option<&CancelSignal>,
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<StepImages, String> {
        if let Some(engine) = self.engine_for(&schema.key) {
            // The engine may report from its own threads, and the caller's
            // progress is heard on this one: the engine runs on a thread of
            // its own and sends what it has done here.
            let (done, heard) = std::sync::mpsc::channel::<f32>();
            return std::thread::scope(|scope| {
                let run = scope.spawn(move || {
                    engine.run_with_parts(
                        schema,
                        request,
                        image,
                        headers,
                        &|| cancel.is_some_and(CancelSignal::is_cancelled),
                        &|fraction| {
                            let _ = done.send(fraction);
                        },
                    )
                });
                // Ends when the engine's thread drops its sender.
                for fraction in heard {
                    progress(fraction, None);
                }
                run.join()
                    .unwrap_or_else(|_| Err(format!("{} stopped unexpectedly", schema.name)))
            });
        }
        let cli = self.rc_astro.as_ref().ok_or_else(rc_astro_not_installed)?;
        cli.process_image(schema, request, image, headers, cancel, &mut |done| {
            progress(done, None)
        })
        .map(StepImages::from)
        .map_err(|error| {
            if cancel.is_some_and(CancelSignal::is_cancelled) {
                format!("{} was stopped", schema.name)
            } else {
                error.to_string()
            }
        })
    }
}

/// A sources folder beside a store: where a picture's tool results are
/// kept, as `<store>.sources`.
pub fn sources_folder(store: &Path) -> PathBuf {
    store.with_extension("sources")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn tool(provider: &str) -> ProcessingStep {
        ProcessingStep {
            provider: provider.to_string(),
            parameters: BTreeMap::new(),
        }
    }

    #[test]
    fn tools_in_a_chains_order_run_as_one_chain() {
        let grow = |chain: &[ProcessingStep], next: &str| -> Option<Vec<String>> {
            extend_chain(chain, &tool(next))
                .map(|chain| chain.into_iter().map(|step| step.provider).collect())
        };
        let chain = vec![tool("bxt"), tool("nxt")];
        assert_eq!(grow(&[], "nxt").unwrap(), ["nxt"]);
        assert_eq!(grow(&chain, "sxt").unwrap(), ["bxt", "nxt", "sxt"]);
        // A chain runs its tools in its own order, and one tool of a kind,
        // so noise reduction then sharpening, or a second noise reduction,
        // starts a chain of its own.
        assert!(grow(&[tool("nxt")], "bxt").is_none());
        assert!(grow(&[tool("nxt")], "noise-model").is_none());
        // The sharpen model is a sharpening tool: it goes before noise
        // reduction, and never after BlurXTerminator in one chain.
        assert_eq!(
            grow(&[tool("sharpen-model")], "noise-model").unwrap(),
            ["sharpen-model", "noise-model"]
        );
        assert!(grow(&[tool("bxt")], "sharpen-model").is_none());
        assert!(grow(&[tool("noise-model")], "sharpen-model").is_none());
        assert!(grow(&[tool("unknown")], "sxt").is_none());
    }

    /// A stand-in for the noise model: it halves every sample, and counts
    /// its runs.
    struct Halving {
        runs: Arc<AtomicUsize>,
    }

    fn halving_schema() -> ExternalToolSchema {
        ExternalToolSchema {
            schema_version: 6,
            cli_version: "halving 1".into(),
            key: steps::NOISE_MODEL.into(),
            name: steps::NOISE_MODEL_NAME.into(),
            ml_version: None,
            licensed: true,
            license_message: None,
            parameters: Vec::new(),
        }
    }

    impl ToolEngine for Halving {
        fn providers(&self) -> Vec<&'static str> {
            vec![steps::NOISE_MODEL]
        }

        fn schema(&self, _provider: &str) -> Result<ExternalToolSchema, String> {
            Ok(halving_schema())
        }

        fn reads_holes(&self) -> bool {
            true
        }

        fn run(
            &self,
            _schema: &ExternalToolSchema,
            _request: &ExternalToolRequest,
            image: &LinearImage,
            _headers: &[(String, seiza_fits::HeaderValue)],
            stopped: &(dyn Fn() -> bool + Sync),
            progress: &(dyn Fn(f32) + Sync),
        ) -> Result<ProcessedStackImage, String> {
            if stopped() {
                return Err("stopped".into());
            }
            self.runs.fetch_add(1, Ordering::SeqCst);
            progress(0.5);
            let mut image = image.clone();
            image.data.iter_mut().for_each(|sample| *sample *= 0.5);
            Ok(ProcessedStackImage {
                image,
                stars: None,
                device: Some("test".into()),
                warnings: Vec::new(),
            })
        }
    }

    #[test]
    fn a_computer_without_rc_astro_says_so_for_each_of_its_tools() {
        let host = LocalHost::with_rc_astro(None);
        let listed = list_tools(&host);
        assert_eq!(listed.len(), steps::PROVIDERS.len());
        for tool in &listed {
            assert!(tool["schema"].is_null(), "{tool}");
            let why = tool["unavailable"].as_str().unwrap();
            assert!(!why.contains("server"), "{why}");
            if steps::is_rc_astro(tool["key"].as_str().unwrap()) {
                assert!(why.contains("rc-astro program was not found"), "{why}");
            }
        }
        // Background extraction is the first thing a chain does.
        assert_eq!(listed[0]["key"], "graxpert");
        assert_eq!(listed[0]["category"], "background");
        assert!(listed[0]["unavailable"]
            .as_str()
            .unwrap()
            .contains("GraXpert was not found"));
        assert_eq!(listed[1]["key"], "bxt");
        assert_eq!(listed[1]["category"], "sharpen");
        assert!(host.schema("gxt").unwrap_err().contains("unknown"));
    }

    #[test]
    fn an_engine_s_provider_is_listed_run_and_kept() {
        let runs = Arc::new(AtomicUsize::new(0));
        let host =
            LocalHost::with_rc_astro(None).with_engine(Box::new(Halving { runs: runs.clone() }));
        let listed = list_tools(&host);
        let model = listed
            .iter()
            .find(|tool| tool["key"] == steps::NOISE_MODEL)
            .unwrap();
        assert_eq!(model["schema"]["cli_version"], "halving 1");
        assert!(model["unavailable"].is_null());

        let folder = tempfile::tempdir().unwrap();
        let input = folder.path().join("input.fits");
        let output = folder.path().join("output.fits");
        // An image that reaches above 1 goes to the tool scaled into 0 to
        // 1 and comes back at its own scale.
        let data: Vec<f32> = (0..64).map(|at| 0.5 + at as f32 * 0.05).collect();
        seiza_fits::write_f32_image(&input, 8, 8, seiza_fits::F32ImageData::Mono(&data), &[])
            .unwrap();
        let heard = Mutex::new(Vec::new());
        let run = ToolRun {
            input: &input,
            tool: tool(steps::NOISE_MODEL),
            output: &output,
            stars: None,
            cache: &folder.path().join("cache"),
            shifted: false,
        };
        let ran = run_tool(
            &host,
            &run,
            &|name, fraction| heard.lock().unwrap().push((name.to_string(), fraction)),
            None,
        )
        .unwrap();
        assert!(!ran.stars);
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        let written = crate::image_io::open_linear_frame(&output).unwrap().image;
        for (before, after) in data.iter().zip(&written.data) {
            assert!((after - before * 0.5).abs() < 1e-5, "{before} {after}");
        }
        assert!(heard
            .lock()
            .unwrap()
            .iter()
            .any(|(name, _)| name == steps::NOISE_MODEL_NAME));
        // The same image and settings again: read from the cache.
        run_tool(&host, &run, &|_, _| {}, None).unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // A run a person stopped does not start the tool.
        std::fs::remove_dir_all(folder.path().join("cache")).unwrap();
        let stopped = CancelSignal::new(|| true);
        assert!(run_tool(&host, &run, &|_, _| {}, Some(&stopped)).is_err());
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    /// A stand-in for Seiza's models: it gives the identity it was made
    /// with, or the problem, and doubles every sample.
    #[cfg(feature = "noise-model")]
    struct Doubling(Result<crate::noise_model::Identity, String>);

    #[cfg(feature = "noise-model")]
    impl crate::noise_model::Engine for Doubling {
        fn identity(
            &self,
            _model: crate::noise_model::Model,
        ) -> Result<crate::noise_model::Identity, String> {
            self.0.clone()
        }

        fn run(
            &self,
            _wanted: &crate::noise_model::Identity,
            image: &LinearImage,
            _settings: crate::noise_model::Settings,
            _stop: &(dyn Fn() -> bool + Sync),
            _progress: &(dyn Fn(f32) + Sync),
        ) -> Result<LinearImage, String> {
            // The chain filled the holes: the sharpen model's card has no
            // guard for them.
            assert!(image.data.iter().all(|sample| sample.is_finite()));
            let mut image = image.clone();
            image.data.iter_mut().for_each(|sample| *sample *= 2.0);
            Ok(image)
        }

        /// A quarter of each sample leaves as the stars. Each part the
        /// step keeps apart is a sixteenth of the sample, out of the
        /// stars.
        fn remove_stars(
            &self,
            _wanted: &crate::noise_model::Identity,
            image: &LinearImage,
            headers: &[(String, seiza_fits::HeaderValue)],
            settings: crate::noise_model::StarRemoval,
            _stop: &(dyn Fn() -> bool + Sync),
            _progress: &(dyn Fn(f32) + Sync),
        ) -> Result<crate::noise_model::StarsRemoved, String> {
            assert!(image.data.iter().all(|sample| sample.is_finite()));
            let mut starless = image.clone();
            let mut stars = image.clone();
            starless.data.iter_mut().for_each(|sample| *sample *= 0.75);
            stars.data.iter_mut().for_each(|sample| *sample *= 0.25);
            let mut parts = crate::star_parts::StarParts::default();
            for made in crate::studio::Made::PARTS {
                if settings.separates(made) {
                    let mut part = image.clone();
                    for (taken, star) in part.data.iter_mut().zip(&mut stars.data) {
                        *taken *= 0.0625;
                        *star -= *taken;
                    }
                    parts.set(made, part)?;
                }
            }
            Ok(crate::noise_model::StarsRemoved {
                starless,
                stars,
                parts,
                notes: vec![format!("{} cards", headers.len())],
            })
        }
    }

    #[cfg(feature = "noise-model")]
    #[test]
    fn the_star_removal_model_is_listed_beside_starxterminator_and_keeps_its_stars() {
        use crate::noise_model::{testing::identity, Model, ModelTool};
        let host = LocalHost::with_rc_astro(None).with_engine(Box::new(ModelTool::with_engine(
            Arc::new(Doubling(Ok(identity("starless-v1")))),
            Model::Starless,
            1,
        )));
        let listed = list_tools(&host);
        let removers: Vec<&serde_json::Value> = listed
            .iter()
            .filter(|tool| tool["category"] == "star_removal")
            .collect();
        assert_eq!(removers.len(), 2);
        assert_eq!(removers[0]["key"], "sxt");
        assert_eq!(removers[1]["key"], steps::STARLESS_MODEL);
        assert_eq!(removers[1]["name"], steps::STARLESS_MODEL_NAME);
        assert!(removers[1]["unavailable"].is_null());
        assert!(!host.reads_holes(steps::STARLESS_MODEL));

        // A chain turns the stars on, and the run returns them beside the
        // starless image. The hole stays a hole in both.
        let folder = tempfile::tempdir().unwrap();
        let image = LinearImage::new(2, 2, 1, vec![0.4, f32::NAN, 0.4, 0.8]).unwrap();
        let step = ProcessingStep {
            provider: steps::STARLESS_MODEL.to_string(),
            parameters: Default::default(),
        };
        let chain = ToolChain::resolve(
            &host,
            &ProcessingChain { steps: vec![step] },
            "studio",
            "mono:job:0",
            "r1",
            None,
        )
        .unwrap();
        assert_eq!(
            chain.config.steps[0].parameters.get("stars"),
            Some(&seiza_stacking::ExternalParameterValue::Bool(true))
        );
        let cards = [("CRVAL1".to_string(), seiza_fits::HeaderValue::Float(10.0))];
        let outcome = run_tool_chain(
            &host,
            folder.path(),
            &chain,
            &image,
            &cards,
            None,
            &mut |_, _| {},
        )
        .unwrap();
        assert!((outcome.image.data[0] - 0.3).abs() < 1e-6);
        assert!(outcome.image.data[1].is_nan());
        let stars = outcome.stars.expect("the stars the model took out");
        assert!((stars.data[3] - 0.2).abs() < 1e-6);
        assert!(stars.data[1].is_nan());
    }

    #[cfg(feature = "noise-model")]
    #[test]
    fn the_sharpen_model_is_listed_beside_blurxterminator_and_says_why_it_cannot_run() {
        use crate::noise_model::{testing::identity, Model, ModelTool, RUNTIME_MISSING};
        let host_with = |engine: Doubling| {
            LocalHost::with_rc_astro(None).with_engine(Box::new(ModelTool::with_engine(
                Arc::new(engine),
                Model::Sharpen,
                1,
            )))
        };
        let missing = host_with(Doubling(Err(RUNTIME_MISSING.into())));
        let listed = list_tools(&missing);
        let sharpeners: Vec<&serde_json::Value> = listed
            .iter()
            .filter(|tool| tool["category"] == "sharpen")
            .collect();
        assert_eq!(sharpeners.len(), 2);
        assert_eq!(sharpeners[0]["key"], "bxt");
        assert_eq!(sharpeners[1]["key"], steps::SHARPEN_MODEL);
        assert_eq!(sharpeners[1]["name"], steps::SHARPEN_MODEL_NAME);
        assert!(sharpeners[1]["schema"].is_null());
        let why = sharpeners[1]["unavailable"].as_str().unwrap();
        assert!(
            why.starts_with("The Seiza sharpen model cannot run here: ONNX Runtime"),
            "{why}"
        );
        // The noise model has no engine on this host, so it says so itself.
        assert!(missing.schema(steps::NOISE_MODEL).is_err());

        let host = host_with(Doubling(Ok(identity("sharpen-v1"))));
        let schema = host.schema(steps::SHARPEN_MODEL).unwrap();
        assert_eq!(schema.parameters[0].name, "stars");
        assert!(!host.reads_holes(steps::SHARPEN_MODEL));
        // A run: the hole stays a hole, and the result is kept by the
        // model's identity and the step's settings.
        let folder = tempfile::tempdir().unwrap();
        let image = LinearImage::new(2, 2, 1, vec![0.25, f32::NAN, 0.25, 0.25]).unwrap();
        let run = |host: &LocalHost, settings: &[(&str, f64)]| {
            let step = ProcessingStep {
                provider: steps::SHARPEN_MODEL.to_string(),
                parameters: settings
                    .iter()
                    .map(|(name, value)| {
                        (
                            name.to_string(),
                            seiza_stacking::ExternalParameterValue::Float(*value),
                        )
                    })
                    .collect(),
            };
            let chain = ToolChain::resolve(
                host,
                &ProcessingChain { steps: vec![step] },
                "studio",
                "mono:job:0",
                "r1",
                None,
            )
            .unwrap();
            let outcome = run_tool_chain(
                host,
                folder.path(),
                &chain,
                &image,
                &[],
                None,
                &mut |_, _| {},
            )
            .unwrap();
            (chain.ids, outcome.image)
        };
        let (ids, sharpened) = run(&host, &[]);
        assert_eq!(sharpened.data[0], 0.5);
        assert!(sharpened.data[1].is_nan());
        // Another setting, or another model, is another result.
        assert_ne!(run(&host, &[("stars", 0.3)]).0, ids);
        let other = host_with(Doubling(Ok(identity("sharpen-v2"))));
        assert_ne!(run(&other, &[]).0, ids);
        assert_eq!(run(&host, &[]).0, ids);
    }

    #[test]
    fn a_store_s_tools_run_on_the_host_and_keep_their_results() {
        let runs = Arc::new(AtomicUsize::new(0));
        let host =
            LocalHost::with_rc_astro(None).with_engine(Box::new(Halving { runs: runs.clone() }));
        let folder = tempfile::tempdir().unwrap();
        let tools = HostTools {
            host: &host,
            cache: folder.path(),
            cancel: None,
        };
        let image = LinearImage::new(4, 4, 1, vec![0.25; 16]).unwrap();
        let chain = [tool(steps::NOISE_MODEL)];
        let run = ChainRun {
            chain: &chain,
            source: "mono:job:0",
            revision: "r1",
            deconvolution: None,
            image: &image,
            headers: &[],
        };
        let first = tools.run_chain(&run, &|_, _| {}).unwrap();
        assert_eq!(first.ids.len(), 1);
        assert!(first
            .image
            .data
            .iter()
            .all(|sample| (sample - 0.125).abs() < 1e-6));
        let again = tools.run_chain(&run, &|_, _| {}).unwrap();
        assert_eq!(again.ids, first.ids);
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(tools.name(&chain[0]), steps::NOISE_MODEL);
        // A tool the computer cannot run is refused before anything runs.
        let missing = [tool("sxt")];
        let refused = tools.run_chain(
            &ChainRun {
                chain: &missing,
                ..run
            },
            &|_, _| {},
        );
        assert!(refused.is_err());
    }
}
