//! The processing steps a stack's linear image can go through before its
//! stretch, by category and provider.
//!
//! A category is what a step does: extract the background, sharpen, reduce
//! noise, remove stars. A provider is what does it: GraXpert, an RC-Astro
//! tool, or one of Seiza's models. A
//! chain runs the categories in a fixed order with at most one provider in
//! each, so a new model is one more provider here and no new flow: the
//! chain's cache, the worker task, the capabilities answer and the controls
//! all read this list.

use serde::{Deserialize, Serialize};

// The categories, the providers and the encoding of a step for an identity
// are shared with PSF Studio.
pub use psf_studio_core::tools::steps::{
    category_of, encoding_identity, identity_json, is_rc_astro, provider, Category, Engine,
    Provider, PROVIDERS,
};

/// One provider a worker can run: its schema gives the name, the version
/// that identifies its output, whether it is licensed, and its parameters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepOffer {
    pub category: Category,
    pub provider: String,
    pub schema: seiza_stacking::ExternalToolSchema,
}

impl StepOffer {
    /// The offer for a schema, when its key is a provider this build knows.
    pub fn of(schema: seiza_stacking::ExternalToolSchema) -> Option<Self> {
        Some(Self {
            category: category_of(&schema.key)?,
            provider: schema.key.clone(),
            schema,
        })
    }
}

/// The offers a registration makes: its `steps`, or, from a worker older
/// than providers, its RC-Astro tools read as offers.
pub fn offers_of(offers: &super::protocol::Offers) -> Vec<StepOffer> {
    if !offers.steps.is_empty() {
        return offers.steps.clone();
    }
    if !offers
        .work
        .contains(&super::protocol::TaskKind::RcAstroStep)
    {
        return Vec::new();
    }
    offers
        .rc_astro
        .iter()
        .cloned()
        .filter_map(StepOffer::of)
        .collect()
}

thread_local! {
    /// The threads the job on this thread leased, while it waits on a step.
    static HELD_THREADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Says, for as long as it lives, that the job on this thread holds
/// `threads` leased workers.
pub struct HeldThreads(usize);

/// Record the workers a job leased, so a step it waits on runs on them
/// rather than leasing again from a budget the job has already taken.
pub fn hold_threads(threads: usize) -> HeldThreads {
    HeldThreads(HELD_THREADS.with(|held| held.replace(threads)))
}

impl Drop for HeldThreads {
    fn drop(&mut self) {
        HELD_THREADS.with(|held| held.set(self.0));
    }
}

/// The threads the job waiting on this thread holds: its pool's size when
/// the step is applied inside the job's `ComputePool`, else what
/// [`hold_threads`] recorded, else 0. A job waits while its step runs, so
/// the step may use them.
pub fn held_threads() -> usize {
    if rayon::current_thread_index().is_some() {
        rayon::current_num_threads()
    } else {
        HELD_THREADS.with(std::cell::Cell::get)
    }
}

/// What fixes a provider no machine offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "ProcessingRemedy")]
#[serde(rename_all = "snake_case")]
pub enum Remedy {
    /// Install RC-Astro's `rc-astro` CLI.
    InstallRcAstro,
    /// License the tool with RC-Astro on a machine that has it.
    License,
    /// Download ONNX Runtime and the noise model in Settings.
    DownloadNoiseModel,
    /// Download ONNX Runtime and the sharpen model in Settings.
    DownloadSharpenModel,
    /// Install GraXpert, and have it download its background model.
    InstallGraxpert,
    /// Change where processing steps run in Settings › Workers: the only
    /// machines that have the provider are ones the placement leaves out.
    ChangePlacement,
    /// Run the step in PSF Studio: PSF Guard's server and workers do not
    /// run the provider.
    RunInPsfStudio,
}

/// What a machine needs to run a step, handed to its runner.
pub struct RunContext<'a> {
    pub inputs: &'a std::collections::BTreeMap<String, std::path::PathBuf>,
    pub output_dir: &'a std::path::Path,
    pub tools: &'a super::LocalTools,
    pub stop: &'a psf_stacking::concurrency::Stop,
    pub report: &'a mut dyn super::TaskReport,
}

/// What every engine does, so a chain, a task and a worker treat every
/// provider alike. An engine with a new model implements this and lists its
/// providers in [`PROVIDERS`].
pub trait StepRunner: Sync {
    /// The schemas of this engine's providers this machine can run now, and
    /// the last problem reading one. A schema is the provider's contract:
    /// its name, the version that identifies its output, whether it is
    /// licensed, and the parameters a step may set, with their ranges.
    fn offers(
        &self,
        tools: &super::LocalTools,
    ) -> (Vec<seiza_stacking::ExternalToolSchema>, Option<String>);

    /// What the server sends a worker with the image, for a step planned
    /// with `schema`. `threads` is how many the waiting job holds, or 0
    /// when it holds none: see [`held_threads`].
    fn payload(
        &self,
        schema: &seiza_stacking::ExternalToolSchema,
        request: &seiza_stacking::ExternalToolRequest,
        headers: &[(String, seiza_fits::HeaderValue)],
        person: bool,
        threads: usize,
    ) -> Result<serde_json::Value, String>;

    /// The files a run writes, and whether the task fails without each.
    fn outputs(&self) -> Vec<(String, bool)>;

    /// Whether the engine reads an image with its uncovered pixels left as
    /// they are. Otherwise the chain fills them before the run.
    fn reads_holes(&self) -> bool;

    /// Run one step on this machine: read `input.fits`, write the outputs.
    fn run(
        &self,
        payload: serde_json::Value,
        context: RunContext<'_>,
    ) -> Result<serde_json::Value, String>;

    /// Why no machine offers a provider of this engine, with what a person
    /// does about it, and the kind of action for the controls.
    fn missing(&self) -> (&'static str, Remedy);
}

/// The runner of an engine's providers.
pub fn runner(engine: Engine) -> &'static dyn StepRunner {
    match engine {
        Engine::RcAstro => &super::rc_astro::RcAstroEngine,
        Engine::SeizaNoiseModel => {
            &super::noise_model::SeizaModelEngine(super::noise_model::Model::Noise)
        }
        Engine::SeizaSharpenModel => {
            &super::noise_model::SeizaModelEngine(super::noise_model::Model::Sharpen)
        }
        Engine::GraXpert => &super::graxpert::GraXpertEngine,
        Engine::SeizaStarlessModel => &StudioOnly,
    }
}

/// Whether PSF Guard's server and workers run an engine's providers. The
/// others are listed for PSF Studio, which runs them in its own process.
pub fn runs_in_psf_guard(engine: Engine) -> bool {
    engine != Engine::SeizaStarlessModel
}

/// The providers PSF Guard's server and workers run, in [`PROVIDERS`]'
/// order: what the server lists in its processing controls.
pub fn providers_here() -> impl Iterator<Item = &'static Provider> {
    PROVIDERS
        .iter()
        .filter(|provider| runs_in_psf_guard(provider.engine))
}

/// Why a step of Seiza's star removal model does not run here.
pub const STUDIO_ONLY: &str = "The Seiza star removal model runs in PSF Studio, on the computer \
                               PSF Studio is on. PSF Guard's server and workers do not run it";

/// The runner of a provider only PSF Studio runs. No machine offers it, so
/// a chain that asks for it reports [`STUDIO_ONLY`] and no task is made.
struct StudioOnly;

impl StepRunner for StudioOnly {
    fn offers(
        &self,
        _tools: &super::LocalTools,
    ) -> (Vec<seiza_stacking::ExternalToolSchema>, Option<String>) {
        (Vec::new(), None)
    }

    fn payload(
        &self,
        _schema: &seiza_stacking::ExternalToolSchema,
        _request: &seiza_stacking::ExternalToolRequest,
        _headers: &[(String, seiza_fits::HeaderValue)],
        _person: bool,
        _threads: usize,
    ) -> Result<serde_json::Value, String> {
        Err(STUDIO_ONLY.into())
    }

    fn outputs(&self) -> Vec<(String, bool)> {
        Vec::new()
    }

    fn reads_holes(&self) -> bool {
        false
    }

    fn run(
        &self,
        _payload: serde_json::Value,
        _context: RunContext<'_>,
    ) -> Result<serde_json::Value, String> {
        Err(STUDIO_ONLY.into())
    }

    fn missing(&self) -> (&'static str, Remedy) {
        (STUDIO_ONLY, Remedy::RunInPsfStudio)
    }
}

/// A processing step task's spec: which provider runs, and what its engine
/// needs, side by side. An RC-Astro provider's fields are the ones an
/// RC-Astro task has always had, so a worker older than providers reads the
/// same spec.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepSpec {
    pub category: Category,
    pub provider: String,
    #[serde(flatten)]
    pub payload: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_seiza_model_is_the_provider_the_shared_list_names() {
        use super::super::noise_model::Model;
        use psf_studio_core::tools::steps::{
            NOISE_MODEL, NOISE_MODEL_NAME, SHARPEN_MODEL, SHARPEN_MODEL_NAME,
        };
        assert_eq!(Model::Noise.tool(), NOISE_MODEL);
        assert_eq!(Model::Noise.name(), NOISE_MODEL_NAME);
        assert_eq!(Model::Sharpen.tool(), SHARPEN_MODEL);
        assert_eq!(Model::Sharpen.name(), SHARPEN_MODEL_NAME);
        for (model, engine, category) in [
            (Model::Noise, Engine::SeizaNoiseModel, Category::Denoise),
            (Model::Sharpen, Engine::SeizaSharpenModel, Category::Sharpen),
        ] {
            let listed = provider(model.tool()).unwrap();
            assert_eq!(listed.engine, engine);
            assert_eq!(listed.category, category);
            // The category a list of tools gives is the stored spelling.
            assert_eq!(
                serde_json::to_value(category).unwrap(),
                serde_json::json!(model.category())
            );
        }
        assert_eq!(category_of("nxt"), Some(Category::Denoise));
        // Each model says what to download when no machine has it.
        assert_eq!(
            runner(Engine::SeizaSharpenModel).missing(),
            (
                super::super::noise_model::SHARPEN_NOT_INSTALLED,
                Remedy::DownloadSharpenModel
            )
        );
        assert_eq!(
            runner(Engine::SeizaNoiseModel).missing().1,
            Remedy::DownloadNoiseModel
        );
    }

    #[test]
    fn the_star_removal_model_is_listed_for_psf_studio_and_not_offered_here() {
        use super::super::noise_model::Model;
        use psf_studio_core::tools::steps::STARLESS_MODEL;
        let listed = provider(Model::Starless.tool()).unwrap();
        assert_eq!(listed.key, STARLESS_MODEL);
        assert_eq!(listed.engine, Engine::SeizaStarlessModel);
        assert_eq!(listed.category, Category::StarRemoval);
        // The server's controls list every provider but this one.
        assert!(!runs_in_psf_guard(listed.engine));
        let here: Vec<&str> = providers_here().map(|provider| provider.key).collect();
        assert_eq!(here.len(), PROVIDERS.len() - 1);
        assert!(!here.contains(&STARLESS_MODEL));
        // A chain that asks for it hears where it runs.
        let studio_only = runner(listed.engine);
        assert_eq!(studio_only.missing(), (STUDIO_ONLY, Remedy::RunInPsfStudio));
        assert!(studio_only.offers(&Default::default()).0.is_empty());
        assert!(!Model::IN_PSF_GUARD.contains(&Model::Starless));
    }
}
