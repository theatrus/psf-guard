//! Processing steps on workers: which worker's provider a chain uses for
//! each step, and one step run as a task on the board. Every provider goes
//! through here, whatever its engine: an RC-Astro tool or a Seiza model.

use seiza_stacking::{ExternalToolRequest, ExternalToolSchema, LinearImage, ProcessedStackImage};
use serde::Serialize;

use super::board::{NewTask, TaskNeeds, WaitError};
use super::Workers;
use crate::remote_work::protocol::TaskKind;
use crate::remote_work::rc_astro::{self as task, StepResult};
use crate::remote_work::steps::{self, Category, Remedy, StepOffer};

pub use crate::remote_work::noise_model::NOT_INSTALLED as NOISE_MODEL_NOT_INSTALLED;
pub use crate::remote_work::rc_astro::NOT_INSTALLED;

/// Where processing steps run, and at what priority.
#[derive(Clone, Copy)]
pub struct RcAstroRunner<'a> {
    pub workers: &'a Workers,
    /// A person waits for the result, so its tasks go ahead of automatic
    /// work.
    pub person: bool,
}

/// Whether a provider can run a step now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum ProviderReadiness {
    Ready,
    /// A machine has it, but none has a license for it.
    NotLicensed,
    /// No machine the placement allows has it.
    NotInstalled,
    /// Only machines the placement leaves out have it: this server under
    /// Workers only, or a worker under This server only.
    Excluded,
}

/// One provider's state, as `GET /api/tools/processing` lists it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "ProcessingProvider")]
pub struct ProviderState {
    pub category: Category,
    pub provider: String,
    pub name: String,
    pub state: ProviderReadiness,
    /// Why it cannot run, with what a person does about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    /// The kind of action that fixes it, for the controls.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub remedy: Option<Remedy>,
    /// The version the next run would use, for a person to read.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    /// The schema the next run would use.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(
        optional,
        type = "import('../../api/types/astrometry').ExternalToolSchema"
    )]
    pub schema: Option<ExternalToolSchema>,
    /// Whether this server has it.
    pub this_server: bool,
    /// The connected workers that have it, by name.
    pub workers: Vec<String>,
    /// The license line the tool printed, which gives the licensee. It is
    /// not sent to a browser: an apply that fails for want of a license
    /// shows it to the person who applied.
    #[serde(skip)]
    license: Option<String>,
}

/// Why a processing step cannot run now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepUnavailable {
    /// The provider's state; `None` when no provider is known by that key.
    pub readiness: Option<ProviderReadiness>,
    /// The kind of action that fixes it.
    pub remedy: Option<Remedy>,
    /// Why, with what a person does about it.
    pub message: String,
}

impl StepUnavailable {
    /// Whether a worker that connects later can run the step: no machine
    /// has rc-astro, the noise model or the sharpen model now, and a worker
    /// that has it joins again some time after a restart.
    pub fn a_worker_may_bring_it(&self) -> bool {
        self.readiness == Some(ProviderReadiness::NotInstalled)
            && matches!(
                self.remedy,
                Some(
                    Remedy::InstallRcAstro
                        | Remedy::DownloadNoiseModel
                        | Remedy::DownloadSharpenModel
                )
            )
    }
}

impl std::fmt::Display for StepUnavailable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl ProviderState {
    /// The schema a step runs with, or why it cannot run.
    fn runnable(&self) -> Result<ExternalToolSchema, StepUnavailable> {
        match (&self.schema, self.state) {
            (Some(schema), ProviderReadiness::Ready) => Ok(schema.clone()),
            _ => Err(StepUnavailable {
                readiness: Some(self.state),
                remedy: self.remedy,
                message: format!(
                    "{}{}",
                    self.reason
                        .clone()
                        .unwrap_or_else(|| format!("{} cannot run", self.name)),
                    self.license
                        .as_deref()
                        .map(|line| format!(" ({line})"))
                        .unwrap_or_default()
                ),
            }),
        }
    }
}

/// One provider's state from the offers of the machines that may run it:
/// other machines' first, by name, then this server's. A licensed schema
/// wins over an unlicensed one. `excluded` is what the machines the
/// placement leaves out offer, so a provider only they have says why it
/// does not run rather than that it is missing.
fn provider_state(
    provider: &steps::Provider,
    offers: &[(String, bool, Vec<StepOffer>)],
    excluded: &[(String, bool, Vec<StepOffer>)],
) -> ProviderState {
    let having: Vec<(&String, bool, &ExternalToolSchema)> = offers
        .iter()
        .filter_map(|(name, local, steps)| {
            let offer = steps.iter().find(|offer| offer.provider == provider.key)?;
            Some((name, *local, &offer.schema))
        })
        .collect();
    let chosen = having
        .iter()
        .find(|(_, _, schema)| schema.licensed)
        .or(having.first());
    let (missing, remedy) = steps::runner(provider.engine).missing();
    let (state, reason, remedy) = match chosen {
        Some((_, _, schema)) if schema.licensed => (ProviderReadiness::Ready, None, None),
        Some((worker, local, schema)) => (
            ProviderReadiness::NotLicensed,
            Some(format!(
                "{} is not licensed {}",
                schema.name,
                if *local {
                    "on this server".to_string()
                } else {
                    format!("on {worker}")
                }
            )),
            Some(Remedy::License),
        ),
        None => match excluded_reason(provider, excluded) {
            Some(reason) => (
                ProviderReadiness::Excluded,
                Some(reason),
                Some(Remedy::ChangePlacement),
            ),
            None => (
                ProviderReadiness::NotInstalled,
                Some(missing.to_string()),
                Some(remedy),
            ),
        },
    };
    ProviderState {
        category: provider.category,
        provider: provider.key.into(),
        name: chosen
            .map(|(_, _, schema)| schema.name.clone())
            .unwrap_or_else(|| provider.name.into()),
        state,
        reason,
        remedy,
        version: chosen.map(|(_, _, schema)| {
            crate::remote_work::noise_model::display_version(&schema.cli_version).to_string()
        }),
        schema: chosen.map(|(_, _, schema)| (*schema).clone()),
        license: chosen
            .filter(|(_, _, schema)| !schema.licensed)
            .and_then(|(_, _, schema)| schema.license_message.clone()),
        this_server: having.iter().any(|(_, local, _)| *local),
        workers: having
            .iter()
            .filter(|(_, local, _)| !local)
            .map(|(name, _, _)| (*name).clone())
            .collect(),
    }
}

/// Why `provider` does not run when only machines the placement leaves out
/// have it, or `None` when none of them has it either.
fn excluded_reason(
    provider: &steps::Provider,
    excluded: &[(String, bool, Vec<StepOffer>)],
) -> Option<String> {
    let having: Vec<(&String, bool, &ExternalToolSchema)> = excluded
        .iter()
        .filter_map(|(name, local, steps)| {
            let offer = steps.iter().find(|offer| offer.provider == provider.key)?;
            Some((name, *local, &offer.schema))
        })
        .collect();
    let (_, _, schema) = having.first()?;
    let name = &schema.name;
    Some(if having.iter().any(|(_, local, _)| *local) {
        format!(
            "{name} is installed on this server, but Processing steps is set to \
             Workers only in Settings › Performance › Workers, and no connected worker has it"
        )
    } else {
        let workers: Vec<&str> = having.iter().map(|(name, _, _)| name.as_str()).collect();
        format!(
            "{name} is installed on {}, but Processing steps is set to This server only \
             in Settings › Performance › Workers, and this server does not have it",
            workers.join(", ")
        )
    })
}

impl Workers {
    /// Whether this server would run a step with `schema` itself, were it
    /// queued now. See [`super::board::Board::runs_here`].
    pub fn step_runs_here(&self, schema: &ExternalToolSchema) -> bool {
        self.refresh_local();
        self.board
            .runs_here(TaskKind::ProcessingStep, &TaskNeeds::step(schema))
    }

    /// The state of every provider PSF Guard runs, in the order a chain
    /// runs their categories.
    /// Probes this server's own when the last probe is a minute old: that
    /// spawns short-lived rc-astro processes, and opens ONNX Runtime when
    /// its library is installed.
    pub fn providers(&self) -> Vec<ProviderState> {
        self.refresh_local();
        let offers = self.board.step_offers();
        let excluded = self.board.excluded_step_offers();
        steps::providers_here()
            .map(|provider| provider_state(provider, &offers, &excluded))
            .collect()
    }

    /// The schema a provider's step runs with, or why it cannot run.
    pub fn step_schema(&self, provider: &str) -> Result<ExternalToolSchema, StepUnavailable> {
        let known = steps::provider(provider).ok_or_else(|| StepUnavailable {
            readiness: None,
            remedy: None,
            message: format!("unknown processing step {provider:?}"),
        })?;
        self.refresh_local();
        provider_state(
            known,
            &self.board.step_offers(),
            &self.board.excluded_step_offers(),
        )
        .runnable()
    }
}

/// PSF Guard's workers as a host of the tools: this server's own, and any
/// connected to it. A step run through this is one a person waits for.
impl psf_studio_core::tools::host::ToolHost for Workers {
    fn schema(&self, provider: &str) -> Result<ExternalToolSchema, String> {
        self.step_schema(provider)
            .map_err(|unavailable| unavailable.message)
    }

    fn reads_holes(&self, provider: &str) -> bool {
        steps::provider(provider)
            .is_some_and(|provider| steps::runner(provider.engine).reads_holes())
    }

    fn version(&self, _provider: &str, schema: &ExternalToolSchema) -> String {
        crate::remote_work::noise_model::display_version(&schema.cli_version).to_string()
    }

    fn run(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        cancel: Option<&seiza_stacking::CancelSignal>,
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<ProcessedStackImage, String> {
        RcAstroRunner {
            workers: self,
            person: true,
        }
        .run(schema, request, image, headers, cancel, progress)
    }
}

impl RcAstroRunner<'_> {
    /// Run one step over `image` on the first worker that offers its
    /// provider at `schema`'s version. `cancel` takes the task off the board, and the
    /// worker running it stops. `progress` is told how much is done and
    /// which worker runs it: `None` for this server.
    pub fn run(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        image: &LinearImage,
        headers: &[(String, seiza_fits::HeaderValue)],
        cancel: Option<&seiza_stacking::CancelSignal>,
        progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<ProcessedStackImage, String> {
        self.workers.refresh_local();
        run_on_board(
            &self.workers.board,
            self.person,
            ToolStep {
                schema,
                request,
                image,
                headers,
            },
            cancel,
            progress,
        )
    }
}

/// One tool step to run: the tool's schema, the request, and the image
/// with its headers.
#[derive(Clone, Copy)]
pub(crate) struct ToolStep<'a> {
    pub(crate) schema: &'a ExternalToolSchema,
    pub(crate) request: &'a ExternalToolRequest,
    pub(crate) image: &'a LinearImage,
    pub(crate) headers: &'a [(String, seiza_fits::HeaderValue)],
}

/// Run one tool over the step's image as a task on `board`, as
/// [`RcAstroRunner::run`] does, without starting this server's own worker.
pub(crate) fn run_on_board(
    board: &std::sync::Arc<super::Board>,
    person: bool,
    step: ToolStep<'_>,
    cancel: Option<&seiza_stacking::CancelSignal>,
    progress: &mut dyn FnMut(f32, Option<&str>),
) -> Result<ProcessedStackImage, String> {
    let ToolStep {
        schema,
        request,
        image,
        headers,
    } = step;
    let provider = steps::provider(&schema.key)
        .ok_or_else(|| format!("unknown processing step {:?}", schema.key))?;
    let runner = steps::runner(provider.engine);
    let ticket = board.ticket()?;
    let input = ticket.dir().join(task::INPUT);
    task::write_image(&input, image)?;
    let spec = steps::StepSpec {
        category: provider.category,
        provider: provider.key.into(),
        // The job that waits holds its leased workers for the step.
        payload: runner.payload(schema, request, headers, person, steps::held_threads())?,
    };
    ticket.submit(NewTask {
        kind: TaskKind::ProcessingStep,
        label: format!(
            "{} on a {}×{} image",
            schema.name, image.width, image.height
        ),
        person,
        needs: TaskNeeds::step(schema),
        spec: serde_json::to_value(&spec).map_err(|error| error.to_string())?,
        inputs: vec![(task::INPUT.into(), input)],
        outputs: runner.outputs(),
    })?;
    let stopped = || cancel.is_some_and(|cancel| cancel.is_cancelled());
    let finished = ticket
        .wait(&stopped, progress)
        .map_err(|error| match error {
            WaitError::Stopped => format!("{} was stopped", schema.name),
            WaitError::NoWorker(message)
            | WaitError::Failed(message)
            | WaitError::Inputs(message) => message,
        })?;
    let result: StepResult = serde_json::from_value(finished.result).map_err(|error| {
        format!(
            "{} sent back a result that could not be read: {error}",
            finished.worker
        )
    })?;
    let processed = finished
        .outputs
        .get(task::PROCESSED)
        .ok_or_else(|| format!("{} sent back no processed image", finished.worker))?;
    Ok(ProcessedStackImage {
        image: task::read_image(processed)?,
        stars: finished
            .outputs
            .get(task::STARS)
            .map(|path| task::read_image(path))
            .transpose()?,
        device: result.device,
        warnings: result.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(licensed: bool, message: Option<&str>) -> StepOffer {
        StepOffer::of(
            serde_json::from_value(serde_json::json!({
                "schema_version": 6, "cli_version": "2.6.6", "key": "nxt",
                "name": "RC-Astro NoiseXTerminator", "ml_version": 3, "licensed": licensed,
                "license_message": message, "parameters": [],
            }))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn a_browser_is_not_sent_the_license_line_but_a_failed_apply_gives_it() {
        let nxt = steps::provider("nxt").unwrap();
        let offers = vec![(
            "studio".to_string(),
            false,
            vec![offer(false, Some("Trial of Ann Example expired"))],
        )];
        let state = provider_state(nxt, &offers, &[]);
        assert_eq!(state.state, ProviderReadiness::NotLicensed);
        assert_eq!(state.remedy, Some(Remedy::License));
        assert_eq!(
            state.reason.as_deref(),
            Some("RC-Astro NoiseXTerminator is not licensed on studio")
        );
        // The handler clears the schema's own copy; nothing else carries it.
        let mut sent = state.clone();
        sent.schema.as_mut().unwrap().license_message = None;
        let json = serde_json::to_string(&sent).unwrap();
        assert!(!json.contains("Ann Example"), "{json}");
        // The person who applies the step is told.
        let refused = state.runnable().unwrap_err();
        assert!(
            refused.message.contains("Trial of Ann Example expired"),
            "{refused}"
        );
    }

    #[test]
    fn graxpert_is_listed_as_background_extraction_with_what_to_do_when_no_machine_has_it() {
        let graxpert = steps::provider("graxpert").unwrap();
        let missing = provider_state(graxpert, &[], &[]);
        assert_eq!(missing.state, ProviderReadiness::NotInstalled);
        assert_eq!(missing.remedy, Some(Remedy::InstallGraxpert));
        let reason = missing.reason.clone().unwrap();
        assert!(reason.contains("background model"), "{reason}");
        assert!(reason.contains("PSF_GUARD_GRAXPERT"), "{reason}");
        // What a browser reads.
        let sent = serde_json::to_value(&missing).unwrap();
        assert_eq!(sent["category"], "background");
        assert_eq!(sent["remedy"], "install_graxpert");
        assert_eq!(sent["name"], "GraXpert");

        let offer =
            StepOffer::of(psf_studio_core::tools::graxpert::schema("3.1.0", "1.0.1")).unwrap();
        let ready = provider_state(graxpert, &[("studio".to_string(), false, vec![offer])], &[]);
        assert_eq!(ready.state, ProviderReadiness::Ready);
        assert_eq!(ready.version.as_deref(), Some("3.1.0 bge-ai 1.0.1"));
        assert_eq!(ready.workers, ["studio"]);
        assert!(!ready.this_server);
        // Its settings are the ones a step may set.
        let schema = ready.runnable().unwrap();
        let names: Vec<&str> = schema
            .parameters
            .iter()
            .map(|parameter| parameter.name.as_str())
            .collect();
        assert_eq!(names, ["smoothing", "division"]);
    }

    #[test]
    fn a_stretch_waits_for_a_worker_only_for_a_tool_a_worker_can_bring() {
        let unavailable = |key: &str, offers: &[(String, bool, Vec<StepOffer>)]| {
            provider_state(steps::provider(key).unwrap(), offers, &[])
                .runnable()
                .unwrap_err()
        };
        // rc-astro, the noise model and the sharpen model come with a worker.
        for key in [
            "nxt",
            psf_studio_core::tools::steps::NOISE_MODEL,
            psf_studio_core::tools::steps::SHARPEN_MODEL,
        ] {
            let missing = unavailable(key, &[]);
            assert_eq!(missing.readiness, Some(ProviderReadiness::NotInstalled));
            assert!(missing.a_worker_may_bring_it(), "{key}: {missing:?}");
        }
        // GraXpert and the steps only PSF Studio runs are not waited for.
        for key in [
            psf_studio_core::tools::graxpert::KEY,
            psf_studio_core::tools::steps::STARLESS_MODEL,
        ] {
            assert!(!unavailable(key, &[]).a_worker_may_bring_it(), "{key}");
        }
        // Nor is a tool a machine has without a license.
        let unlicensed = unavailable(
            "nxt",
            &[("studio".to_string(), false, vec![offer(false, None)])],
        );
        assert_eq!(unlicensed.readiness, Some(ProviderReadiness::NotLicensed));
        assert!(!unlicensed.a_worker_may_bring_it());
        // An unknown step has no provider state at all.
        let unknown = Workers::default().step_schema("no-such-step").unwrap_err();
        assert_eq!(unknown.readiness, None);
        assert!(!unknown.a_worker_may_bring_it());
    }

    #[test]
    fn a_provider_no_machine_has_reports_what_to_do_and_one_that_is_ready_reports_nothing() {
        let nxt = steps::provider("nxt").unwrap();
        let missing = provider_state(nxt, &[], &[]);
        assert_eq!(missing.state, ProviderReadiness::NotInstalled);
        assert_eq!(missing.remedy, Some(Remedy::InstallRcAstro));
        assert_eq!(missing.reason.as_deref(), Some(NOT_INSTALLED));
        let model = steps::provider(crate::remote_work::noise_model::TOOL).unwrap();
        assert_eq!(
            provider_state(model, &[], &[]).remedy,
            Some(Remedy::DownloadNoiseModel)
        );
        // A licensed copy on this server wins over an unlicensed one on a
        // worker, and the provider is ready with no reason.
        let ready = provider_state(
            nxt,
            &[
                ("studio".to_string(), false, vec![offer(false, None)]),
                ("This server".to_string(), true, vec![offer(true, None)]),
            ],
            &[],
        );
        assert_eq!(ready.state, ProviderReadiness::Ready);
        assert_eq!(ready.reason, None);
        assert!(ready.this_server);
        assert_eq!(ready.workers, ["studio"]);
    }
}
