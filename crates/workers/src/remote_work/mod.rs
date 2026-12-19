//! Work that runs on a worker: a `psf-guard worker` process on another
//! machine, or this server's own worker. The server's task board hands each
//! worker tasks it can run; see `docs/design/remote-workers.md`.
//!
//! This module holds what both sides share: the wire protocol, and how each
//! kind of task runs on whichever worker claims it.

pub mod graxpert;
pub mod noise_model;
pub mod protocol;
pub mod rc_astro;
pub mod steps;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use protocol::{FailureCause, TaskKind};

/// Why a task failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskError {
    pub message: String,
    pub cause: FailureCause,
}

impl TaskError {
    /// A failure that the task's inputs decide.
    pub fn from_inputs(message: String) -> Self {
        Self {
            message,
            cause: FailureCause::Inputs,
        }
    }
}

impl std::fmt::Display for TaskError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<String> for TaskError {
    fn from(message: String) -> Self {
        Self {
            message,
            cause: FailureCause::Other,
        }
    }
}

impl From<&str> for TaskError {
    fn from(message: &str) -> Self {
        message.to_string().into()
    }
}

/// The tools installed on a worker.
#[derive(Clone, Default)]
pub struct LocalTools {
    pub rc_astro: Option<seiza_stacking::RcAstroCli>,
    /// GraXpert, when it is installed here: the provider of background
    /// extraction steps.
    pub graxpert: Option<graxpert::GraXpert>,
    /// What runs Seiza's models here: the noise model and the sharpen
    /// model. `None` on a worker that leaves them out.
    pub seiza_models: Option<Arc<dyn noise_model::Engine>>,
    /// The threads a model run may use, given whether a person waits for
    /// it. This server leases them from its shared budget; `None` uses
    /// this machine's share of its cores.
    pub compute: Option<ComputeSource>,
    /// Blocks while a person's work runs on this machine, or until the
    /// given stop says so. This server sets it; automatic model runs call
    /// it between tiles.
    pub yield_to_person: Option<YieldHook>,
    /// Whether these are this server's own tools: its worker runs a step on
    /// the workers the waiting job leased.
    pub this_server: bool,
    /// How many tasks the worker runs at once; a stack channel takes this
    /// share of its cores and memory.
    pub slots: usize,
    /// What stacks a channel for a stack-channel task: PSF Guard's stack
    /// previews. A worker without it does not offer to stack.
    pub stack_channel: Option<ChannelStacker>,
}

/// Stacks one channel of a stack-channel task. It is given the task's spec,
/// where each input is, the folder for the outputs, the folder for scratch
/// files, the number of tasks the worker runs at once (the channel takes
/// that share of the cores and memory), the task's stop and its report.
pub type ChannelStacker = fn(
    serde_json::Value,
    &std::collections::BTreeMap<String, PathBuf>,
    &Path,
    &Path,
    usize,
    &psf_stacking::concurrency::Stop,
    &mut dyn TaskReport,
) -> Result<serde_json::Value, TaskError>;

/// Waits for a person's work to end, unless the stop it is given fires.
pub type YieldHook = Arc<dyn Fn(&dyn Fn() -> bool) + Send + Sync>;

/// Threads granted to one task. Dropping `hold` gives them back.
pub struct Compute {
    pub threads: usize,
    pub hold: Option<Box<dyn std::any::Any + Send>>,
}

/// Grants threads to a task, given whether a person waits for it.
pub type ComputeSource = Arc<dyn Fn(bool) -> Compute + Send + Sync>;

impl LocalTools {
    /// What the worker takes, for its registration: what it can run,
    /// narrowed to `choice`. Spawns short-lived processes to read the
    /// RC-Astro schemas.
    pub fn offers(
        &self,
        threads: usize,
        choice: &WorkChoice,
    ) -> (protocol::Offers, Option<String>) {
        // Every engine reports the providers it can run here.
        let mut steps = Vec::new();
        let mut problem = None;
        for engine in [
            steps::Engine::GraXpert,
            steps::Engine::RcAstro,
            steps::Engine::SeizaSharpenModel,
            steps::Engine::SeizaNoiseModel,
        ] {
            let (schemas, engine_problem) = steps::runner(engine).offers(self);
            problem = problem.or(engine_problem);
            steps.extend(
                schemas
                    .into_iter()
                    .filter(|schema| choice.takes_provider(&schema.key))
                    .filter_map(steps::StepOffer::of),
            );
        }
        // Servers older than providers read the RC-Astro tools here, and
        // `work` as the kinds they know.
        let rc_astro: Vec<_> = steps
            .iter()
            .filter(|offer| steps::is_rc_astro(&offer.provider))
            .map(|offer| offer.schema.clone())
            .collect();
        let mut work = Vec::new();
        if !rc_astro.is_empty() {
            work.push(TaskKind::RcAstroStep);
        }
        let stacks = choice.takes_stack() && self.stack_channel.is_some();
        if stacks {
            work.push(TaskKind::StackChannel);
        }
        (
            protocol::Offers {
                threads,
                slots: 1,
                work,
                rc_astro,
                stacking_version: stacks
                    .then(|| psf_stacking::hosted::SEIZA_STACKING_OUTPUT_VERSION.into()),
                stacking_release: stacks.then(|| psf_guard_core::VERSION.into()),
                steps,
                rc_astro_path: self
                    .rc_astro
                    .as_ref()
                    .map(|cli| cli.executable().display().to_string()),
                license_check: self.rc_astro.is_some(),
            },
            problem,
        )
    }
}

/// What a running task tells whoever runs it.
pub trait TaskReport: Send {
    /// How much of the task is done, from 0 to 1.
    fn fraction(&mut self, done: f32);
    /// Something that happened, as the task's kind defines it.
    fn event(&mut self, event: serde_json::Value);
    /// A running image of the work, as a PNG, integrating `frames` frames.
    /// Only the newest is sent, and one that cannot be sent is dropped.
    fn preview(&mut self, _png: Vec<u8>, _frames: u32) {}
}

/// The work a worker takes, from its `--work` choices: everything it can
/// run when there are none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkChoice {
    /// The RC-Astro tools it takes, or `None` for every one.
    rc_astro_tools: Option<Vec<String>>,
    /// Whether it takes stack builds.
    stack: bool,
    /// Which of Seiza's models it runs.
    models: Vec<noise_model::Model>,
    /// Whether it runs GraXpert.
    graxpert: bool,
}

impl Default for WorkChoice {
    fn default() -> Self {
        Self {
            rc_astro_tools: None,
            stack: true,
            models: noise_model::Model::IN_PSF_GUARD.to_vec(),
            graxpert: true,
        }
    }
}

/// The `--work` choices, for the command's help and its errors.
pub const WORK_CHOICES: &str = "stack, processing or rc-astro (every processing step), \
     graxpert, noise-model, sharpen-model, bxt, nxt or sxt";

impl WorkChoice {
    /// Read `--work` values: `processing`, or `rc-astro` as it was called
    /// when RC-Astro's tools were the only providers, takes every
    /// processing step; a provider's key, such as `bxt`, `graxpert`,
    /// `noise-model` or `sharpen-model`, takes that provider.
    pub fn parse(values: &[String]) -> Result<Self, String> {
        if values.is_empty() {
            return Ok(Self::default());
        }
        let mut tools = Vec::new();
        let mut stack = false;
        let mut models = Vec::new();
        let mut graxpert = false;
        for value in values {
            let value = value.trim().to_ascii_lowercase();
            match value.as_str() {
                "stack" => stack = true,
                // The choice that was RC-Astro's alone covers every provider
                // of a processing step, as the server's placement does.
                "rc-astro" | "processing" => {
                    tools.extend(rc_astro::TOOLS.iter().map(|tool| tool.to_string()));
                    models.extend(noise_model::Model::IN_PSF_GUARD);
                    graxpert = true;
                }
                graxpert::KEY => graxpert = true,
                tool if rc_astro::TOOLS.contains(&tool) => tools.push(tool.to_string()),
                key => match noise_model::Model::from_tool(key) {
                    Some(model) => models.push(model),
                    None => return Err(format!("--work must be {WORK_CHOICES}, not '{value}'")),
                },
            }
        }
        tools.sort();
        tools.dedup();
        models.dedup();
        Ok(Self {
            rc_astro_tools: Some(tools),
            stack,
            models,
            graxpert,
        })
    }

    /// The processing steps only, as this server's own worker takes: the
    /// RC-Astro tools, Seiza's models and GraXpert. This server stacks its
    /// builds in process.
    pub fn processing_only() -> Self {
        Self {
            stack: false,
            ..Self::default()
        }
    }

    pub fn takes_stack(&self) -> bool {
        self.stack
    }

    /// Whether it runs one of Seiza's models.
    pub fn takes_model(&self, model: noise_model::Model) -> bool {
        self.models.contains(&model)
    }

    /// Whether it takes a provider's steps, by the provider's key.
    pub fn takes_provider(&self, provider: &str) -> bool {
        match steps::provider(provider).map(|found| found.engine) {
            Some(steps::Engine::RcAstro) => self.takes_rc_astro_tool(provider),
            Some(steps::Engine::SeizaNoiseModel) => self.takes_model(noise_model::Model::Noise),
            Some(steps::Engine::SeizaSharpenModel) => self.takes_model(noise_model::Model::Sharpen),
            Some(steps::Engine::GraXpert) => self.graxpert,
            // PSF Studio runs the star removal model; a worker does not.
            Some(steps::Engine::SeizaStarlessModel) | None => false,
        }
    }

    /// Whether it takes any RC-Astro tool.
    pub fn takes_rc_astro(&self) -> bool {
        self.rc_astro_tools
            .as_ref()
            .is_none_or(|tools| !tools.is_empty())
    }

    pub fn takes_rc_astro_tool(&self, tool: &str) -> bool {
        self.rc_astro_tools
            .as_ref()
            .is_none_or(|tools| tools.iter().any(|taken| taken == tool))
    }
}

/// Run a task on this machine. The context's `inputs` gives where each
/// input is; outputs are written into its `output_dir` under their names,
/// and scratch files go in `work_dir`. Returns the task's result.
pub fn execute(
    kind: TaskKind,
    spec: serde_json::Value,
    work_dir: &Path,
    context: steps::RunContext<'_>,
) -> Result<serde_json::Value, TaskError> {
    match kind {
        // What a server older than providers sends: an RC-Astro step, whose
        // spec is the RC-Astro engine's payload.
        TaskKind::RcAstroStep => steps::runner(steps::Engine::RcAstro)
            .run(spec, context)
            .map_err(TaskError::from),
        TaskKind::ProcessingStep => {
            let spec: steps::StepSpec = serde_json::from_value(spec)
                .map_err(|error| format!("The processing step could not be read: {error}"))?;
            let provider = steps::provider(&spec.provider).ok_or_else(|| {
                format!(
                    "This worker does not know the provider {:?}; update PSF Guard on it",
                    spec.provider
                )
            })?;
            steps::runner(provider.engine)
                .run(spec.payload, context)
                .map_err(TaskError::from)
        }
        TaskKind::StackChannel => {
            let steps::RunContext {
                inputs,
                output_dir,
                tools,
                stop,
                report,
            } = context;
            let stack_channel = tools
                .stack_channel
                .ok_or("This worker cannot stack channels; update PSF Guard on it")?;
            stack_channel(
                spec,
                inputs,
                output_dir,
                work_dir,
                tools.slots,
                stop,
                report,
            )
        }
    }
}

/// This machine's host name, when it can be read.
pub fn machine_name() -> Option<String> {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(unix)]
    let name = {
        let mut buffer = [0u8; 256];
        // SAFETY: gethostname writes at most `buffer.len()` bytes into it.
        let read = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
        (read == 0).then(|| {
            let end = buffer
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(buffer.len());
            String::from_utf8_lossy(&buffer[..end]).into_owned()
        })
    };
    #[cfg(not(any(unix, windows)))]
    let name: Option<String> = None;
    name.map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

/// A file's SHA-256 in lowercase hex, and its size.
pub fn file_digest(path: &Path) -> std::io::Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    Ok((hex(&hasher.finalize()), size))
}

/// Bytes in lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut text, "{byte:02x}").expect("writing to a String cannot fail");
    }
    text
}

/// Where a server path is on this machine, through the first map whose
/// server folder holds it. `None` when no map reaches it. No maps means
/// the same paths.
pub fn map_path(maps: &[protocol::PathMap], server_path: &str) -> Option<PathBuf> {
    if maps.is_empty() {
        return Some(PathBuf::from(server_path));
    }
    let path = Path::new(server_path);
    maps.iter().find_map(|map| {
        let rest = path.strip_prefix(&map.server).ok()?;
        Some(Path::new(&map.local).join(rest))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::PathMap;

    #[test]
    fn a_map_moves_a_server_path_onto_the_worker() {
        let maps = vec![
            PathMap {
                server: "/srv/psf".into(),
                local: "/mnt/psf".into(),
            },
            PathMap {
                server: "/data".into(),
                local: "D:/data".into(),
            },
        ];
        assert_eq!(
            map_path(&maps, "/srv/psf/workers/t1/input.fits"),
            Some(PathBuf::from("/mnt/psf/workers/t1/input.fits"))
        );
        assert_eq!(
            map_path(&maps, "/data/x.fits"),
            Some(Path::new("D:/data").join("x.fits"))
        );
        // A path that only starts with the same letters is not inside.
        assert_eq!(map_path(&maps, "/srv/psfother/x"), None);
        assert_eq!(map_path(&[], "/a/b"), Some(PathBuf::from("/a/b")));
    }

    #[test]
    fn work_choices_narrow_the_rc_astro_tools() {
        let everything = WorkChoice::parse(&[]).unwrap();
        assert!(rc_astro::TOOLS
            .iter()
            .all(|tool| everything.takes_rc_astro_tool(tool)));
        // `rc-astro`, saved by settings from before the noise model, and
        // `processing` both mean every processing step.
        let all = WorkChoice::parse(&["RC-Astro".into()]).unwrap();
        assert_eq!(all, WorkChoice::parse(&["processing".into()]).unwrap());
        assert!(rc_astro::TOOLS.iter().all(|tool| all.takes_provider(tool)));
        assert!(all.takes_provider(noise_model::TOOL));
        assert!(all.takes_provider(noise_model::SHARPEN_TOOL));
        assert!(!all.takes_stack());
        // The three tools by key leave the models out.
        assert!(!everything_listed().takes_model(noise_model::Model::Noise));
        assert!(!everything_listed().takes_model(noise_model::Model::Sharpen));
        let some = WorkChoice::parse(&["bxt".into(), "sxt".into(), "bxt".into()]).unwrap();
        assert!(some.takes_rc_astro_tool("bxt"));
        assert!(some.takes_rc_astro_tool("sxt"));
        assert!(!some.takes_rc_astro_tool("nxt"));
        let refused = WorkChoice::parse(&["gpu".into()]).unwrap_err();
        assert!(refused.contains("rc-astro"), "{refused}");
        // Listing RC-Astro tools leaves stacking out, and `stack` takes it.
        assert!(everything.takes_stack());
        assert!(!some.takes_stack());
        let stack = WorkChoice::parse(&["stack".into()]).unwrap();
        assert!(stack.takes_stack());
        assert!(!stack.takes_rc_astro_tool("bxt"));
        // Each model is a choice of its own, beside the RC-Astro tools.
        use noise_model::Model;
        for model in Model::IN_PSF_GUARD {
            assert!(everything.takes_model(model));
            assert!(all.takes_model(model));
            assert!(!stack.takes_model(model));
            assert!(WorkChoice::processing_only().takes_model(model));
        }
        let model = WorkChoice::parse(&["noise-model".into(), "nxt".into()]).unwrap();
        assert!(model.takes_model(Model::Noise));
        assert!(!model.takes_model(Model::Sharpen));
        assert!(model.takes_rc_astro_tool("nxt"));
        assert!(!model.takes_stack());
        let sharpen = WorkChoice::parse(&["Sharpen-Model".into()]).unwrap();
        assert!(sharpen.takes_provider(noise_model::SHARPEN_TOOL));
        assert!(!sharpen.takes_provider(noise_model::TOOL));
        assert!(!sharpen.takes_rc_astro_tool("bxt"));
    }

    /// A stacker for tests that only read offers.
    fn stacks_nothing(
        _: serde_json::Value,
        _: &std::collections::BTreeMap<String, PathBuf>,
        _: &Path,
        _: &Path,
        _: usize,
        _: &psf_stacking::concurrency::Stop,
        _: &mut dyn TaskReport,
    ) -> Result<serde_json::Value, TaskError> {
        Err("This test stacks nothing".into())
    }

    #[test]
    fn a_worker_offers_to_stack_only_when_it_has_a_stacker() {
        let stack = WorkChoice::parse(&["stack".into()]).unwrap();
        let (without, _) = LocalTools {
            slots: 1,
            ..Default::default()
        }
        .offers(4, &stack);
        assert!(without.work.is_empty());
        assert_eq!(without.stacking_version, None);
        assert_eq!(without.stacking_release, None);
        let (with, _) = LocalTools {
            slots: 1,
            stack_channel: Some(stacks_nothing),
            ..Default::default()
        }
        .offers(4, &stack);
        assert_eq!(with.work, vec![TaskKind::StackChannel]);
        assert!(with.stacking_version.is_some());
        assert!(with.stacking_release.is_some());
    }

    #[test]
    fn a_worker_offers_the_noise_model_only_when_it_can_run_it() {
        let offers = |engine: Arc<dyn noise_model::Engine>, work: &[String]| {
            LocalTools {
                seiza_models: Some(engine),
                slots: 1,
                stack_channel: Some(stacks_nothing),
                ..Default::default()
            }
            .offers(4, &WorkChoice::parse(work).unwrap())
            .0
        };
        let model = |offers: &protocol::Offers| {
            offers
                .steps
                .iter()
                .find(|offer| offer.provider == noise_model::TOOL)
                .map(|offer| (offer.category, offer.schema.cli_version.clone()))
        };
        let installed = noise_model::testing::FixedEngine::new("noise-v1");
        let offered = offers(installed.clone(), &[]);
        assert_eq!(
            model(&offered),
            Some((
                steps::Category::Denoise,
                noise_model::testing::identity("noise-v1").version()
            ))
        );
        // A server older than providers reads `work` as a list of the kinds
        // it knows, and a registration with a kind it does not know fails.
        assert!(!offered.work.contains(&TaskKind::ProcessingStep));
        let wire = serde_json::to_value(&offered).unwrap();
        assert_eq!(wire["work"], serde_json::json!(["stack_channel"]));
        assert_eq!(model(&offers(installed.clone(), &["stack".into()])), None);
        // A desktop worker saved with the RC-Astro choice offers the model.
        assert!(model(&offers(installed.clone(), &["rc-astro".into()])).is_some());
        assert!(model(&offers(installed, &["bxt".into()])).is_none());
        let missing = noise_model::testing::FixedEngine::missing("ONNX Runtime is not installed");
        assert_eq!(model(&offers(missing, &[])), None);
    }

    #[test]
    fn a_worker_offers_the_sharpen_model_as_a_sharpening_step_when_it_has_it() {
        let offers = |engine: Arc<dyn noise_model::Engine>, work: &[&str]| {
            let work: Vec<String> = work.iter().map(|choice| choice.to_string()).collect();
            LocalTools {
                seiza_models: Some(engine),
                slots: 1,
                ..Default::default()
            }
            .offers(4, &WorkChoice::parse(&work).unwrap())
            .0
        };
        let providers = |offers: &protocol::Offers| -> Vec<(steps::Category, String)> {
            offers
                .steps
                .iter()
                .map(|offer| (offer.category, offer.provider.clone()))
                .collect()
        };
        // A worker with the noise model alone offers no sharpening step.
        let noise_only = noise_model::testing::FixedEngine::new("noise-v1");
        assert_eq!(
            providers(&offers(noise_only, &[])),
            [(steps::Category::Denoise, noise_model::TOOL.to_string())]
        );
        let both = noise_model::testing::FixedEngine::with(&["noise-v1", "sharpen-v1"]);
        let offered = offers(both.clone(), &[]);
        assert_eq!(
            providers(&offered),
            [
                (
                    steps::Category::Sharpen,
                    noise_model::SHARPEN_TOOL.to_string()
                ),
                (steps::Category::Denoise, noise_model::TOOL.to_string()),
            ]
        );
        // The offer's version is the model's identity, which a task
        // demands and a result's cache identity includes.
        assert_eq!(
            offered.steps[0].schema.cli_version,
            noise_model::testing::identity("sharpen-v1").version()
        );
        assert_ne!(
            offered.steps[0].schema.cli_version,
            offered.steps[1].schema.cli_version
        );
        // `--work` narrows to one model, and `processing` takes both.
        assert_eq!(
            providers(&offers(both.clone(), &["sharpen-model"])),
            [(
                steps::Category::Sharpen,
                noise_model::SHARPEN_TOOL.to_string()
            )]
        );
        assert_eq!(providers(&offers(both.clone(), &["processing"])).len(), 2);
        assert!(providers(&offers(both, &["stack"])).is_empty());
    }

    #[test]
    fn a_worker_offers_graxpert_as_the_background_extraction_when_it_has_it() {
        use psf_studio_core::tools::graxpert::testing::{rising_model, stand_in};
        let folder = tempfile::tempdir().unwrap();
        let program = stand_in(folder.path(), &rising_model(4, 4, 1, 0.1, 0.2));
        let offers = |work: &[&str]| {
            let work: Vec<String> = work.iter().map(|choice| choice.to_string()).collect();
            LocalTools {
                graxpert: Some(program.clone()),
                slots: 1,
                ..Default::default()
            }
            .offers(4, &WorkChoice::parse(&work).unwrap())
            .0
        };
        let providers = |offers: &protocol::Offers| -> Vec<(steps::Category, String)> {
            offers
                .steps
                .iter()
                .map(|offer| (offer.category, offer.provider.clone()))
                .collect()
        };
        let graxpert = [(steps::Category::Background, "graxpert".to_string())];
        let offered = offers(&[]);
        assert_eq!(providers(&offered), graxpert);
        // GraXpert's version and background model identify a result.
        assert_eq!(offered.steps[0].schema.cli_version, "9.9.9 bge-ai 1.0.1");
        // It is no RC-Astro tool: a server older than providers is told of
        // none.
        assert!(offered.rc_astro.is_empty());
        // `--work` takes it by name, with every processing step, and with
        // the choice that was RC-Astro's alone; other choices leave it out.
        for work in [["graxpert"], ["processing"], ["rc-astro"]] {
            assert_eq!(providers(&offers(&work)), graxpert, "{work:?}");
        }
        for work in [["stack"], ["bxt"], ["noise-model"]] {
            assert!(providers(&offers(&work)).is_empty(), "{work:?}");
        }
        assert!(WORK_CHOICES.contains("graxpert"));
    }

    #[test]
    fn a_worker_older_than_providers_offers_its_rc_astro_tools_as_providers() {
        // What a worker of an earlier release registers with.
        let old: protocol::Offers = serde_json::from_value(serde_json::json!({
            "threads": 4,
            "work": ["rc_astro_step"],
            "rc_astro": [{
                "schema_version": 6, "cli_version": "2.6.6", "key": "nxt",
                "name": "RC-Astro NoiseXTerminator", "ml_version": 3, "licensed": true,
                "license_message": null, "parameters": [],
            }],
        }))
        .unwrap();
        assert!(old.steps.is_empty());
        let read = steps::offers_of(&old);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].provider, "nxt");
        assert_eq!(read[0].category, steps::Category::Denoise);
        // One that left RC-Astro out of `--work` offers none.
        let narrowed = protocol::Offers {
            work: vec![TaskKind::StackChannel],
            ..old
        };
        assert!(steps::offers_of(&narrowed).is_empty());
    }

    fn everything_listed() -> WorkChoice {
        WorkChoice::parse(&["bxt".into(), "nxt".into(), "sxt".into()]).unwrap()
    }

    #[test]
    fn digests_are_lowercase_hex_of_the_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, b"abc").unwrap();
        let (digest, size) = file_digest(&path).unwrap();
        assert_eq!(size, 3);
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
