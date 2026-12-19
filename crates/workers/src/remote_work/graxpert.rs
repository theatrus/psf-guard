//! GraXpert's background extraction over one image, as a worker task.
//!
//! GraXpert is a provider of the processing chain's first category,
//! Background extraction, beside RC-Astro's tools and Seiza's models. The
//! server writes the image to `input.fits` and sends the version the step
//! was planned with and the step's settings. The worker runs GraXpert and
//! writes `processed.fits`.
//!
//! Finding GraXpert, its version and background model, and the run itself
//! are in `psf_studio_core::tools::graxpert`, which PSF Studio runs too. A
//! machine offers the provider only when GraXpert is installed there and
//! has a background model: PSF Guard never makes GraXpert download one.

use std::path::Path;

pub use psf_studio_core::tools::graxpert::{
    locate, not_installed, turned_off, GraXpert, Settings, DIVISION, KEY, NAME, SMOOTHING, VARIABLE,
};
use seiza_stacking::{ExternalToolRequest, ExternalToolSchema};
use serde::{Deserialize, Serialize};

use super::rc_astro::StepResult;

pub const INPUT: &str = super::rc_astro::INPUT;
pub const PROCESSED: &str = super::rc_astro::PROCESSED;

/// What the server sends with the image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepSpec {
    /// The schema the step was planned with: GraXpert's version and
    /// background model. A worker whose own differ fails the task instead
    /// of writing other pixels under this identity.
    pub schema: ExternalToolSchema,
    /// The step's settings, by their names in the schema.
    pub request: ExternalToolRequest,
}

/// The message when no machine has GraXpert with a background model, with
/// what to do.
pub const NOT_INSTALLED: &str =
    "GraXpert with a background model is not installed on this server or on a connected \
     worker. Install GraXpert, choose AI as its interpolation method and run a background \
     extraction once so GraXpert downloads its model. If GraXpert is installed where PSF \
     Guard does not look, set PSF_GUARD_GRAXPERT to the program";

/// GraXpert as a provider of processing steps.
pub struct GraXpertEngine;

impl super::steps::StepRunner for GraXpertEngine {
    fn offers(&self, tools: &super::LocalTools) -> (Vec<ExternalToolSchema>, Option<String>) {
        // A machine without GraXpert has nothing to report: GraXpert is
        // optional. One with the program and no model says so.
        match tools.graxpert.as_ref().map(GraXpert::schema) {
            None => (Vec::new(), None),
            Some(Ok(schema)) => (vec![schema], None),
            Some(Err(problem)) => (Vec::new(), Some(problem)),
        }
    }

    fn payload(
        &self,
        schema: &ExternalToolSchema,
        request: &ExternalToolRequest,
        _headers: &[(String, seiza_fits::HeaderValue)],
        _person: bool,
        _threads: usize,
    ) -> Result<serde_json::Value, String> {
        // Refused here, before an image is sent anywhere.
        Settings::of(request)?;
        serde_json::to_value(StepSpec {
            schema: schema.clone(),
            request: request.clone(),
        })
        .map_err(|error| error.to_string())
    }

    fn outputs(&self) -> Vec<(String, bool)> {
        vec![(PROCESSED.into(), true)]
    }

    /// GraXpert reads every pixel as sky, so the chain fills an image's
    /// uncovered pixels before the run and empties them after it.
    fn reads_holes(&self) -> bool {
        false
    }

    fn run(
        &self,
        payload: serde_json::Value,
        context: super::steps::RunContext<'_>,
    ) -> Result<serde_json::Value, String> {
        let spec: StepSpec = serde_json::from_value(payload)
            .map_err(|error| format!("The GraXpert task could not be read: {error}"))?;
        let program = context
            .tools
            .graxpert
            .as_ref()
            .ok_or("GraXpert is not installed on this worker")?;
        let input = context
            .inputs
            .get(INPUT)
            .ok_or("The GraXpert task has no input image")?;
        let report = std::cell::RefCell::new(context.report);
        let stop = context.stop;
        let result = run(
            program,
            &spec,
            input,
            context.output_dir,
            &|| stop.requested(),
            &|fraction| report.borrow_mut().fraction(fraction),
        )?;
        serde_json::to_value(result).map_err(|error| error.to_string())
    }

    fn missing(&self) -> (&'static str, super::steps::Remedy) {
        (NOT_INSTALLED, super::steps::Remedy::InstallGraxpert)
    }
}

/// Run the step: read `input`, run GraXpert, and write the result into
/// `output_dir`.
pub fn run(
    program: &GraXpert,
    spec: &StepSpec,
    input: &Path,
    output_dir: &Path,
    stop: &dyn Fn() -> bool,
    progress: &dyn Fn(f32),
) -> Result<StepResult, String> {
    let image = super::rc_astro::read_image(input)?;
    let processed = psf_studio_core::tools::graxpert::run_planned(
        program,
        &spec.schema,
        &spec.request,
        &image,
        stop,
        progress,
    )?;
    super::rc_astro::write_image(&output_dir.join(PROCESSED), &processed)?;
    Ok(StepResult {
        device: None,
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote_work::steps::{Category, StepRunner};
    use psf_studio_core::tools::graxpert::testing::{arguments, rising_model, stand_in};
    use seiza_stacking::{ExternalParameterValue, LinearImage};

    struct Quiet;
    impl crate::remote_work::TaskReport for Quiet {
        fn fraction(&mut self, _: f32) {}
        fn event(&mut self, _: serde_json::Value) {}
    }

    #[test]
    fn a_machine_offers_graxpert_only_with_the_program_and_its_model() {
        let none = crate::remote_work::LocalTools::default();
        assert_eq!(GraXpertEngine.offers(&none).0.len(), 0);
        assert_eq!(GraXpertEngine.offers(&none).1, None);

        let folder = tempfile::tempdir().unwrap();
        let program = stand_in(folder.path(), &rising_model(8, 8, 1, 0.1, 0.2));
        let tools = crate::remote_work::LocalTools {
            graxpert: Some(program),
            ..Default::default()
        };
        let (offered, problem) = GraXpertEngine.offers(&tools);
        assert_eq!(problem, None);
        assert_eq!(offered[0].key, "graxpert");
        assert_eq!(offered[0].cli_version, "9.9.9 bge-ai 1.0.1");
        let offer = crate::remote_work::steps::StepOffer::of(offered[0].clone()).unwrap();
        assert_eq!(offer.category, Category::Background);
        // The program without a model is not offered, and says why.
        std::fs::remove_dir_all(folder.path().join("data")).unwrap();
        let (offered, problem) = GraXpertEngine.offers(&tools);
        assert!(offered.is_empty());
        assert!(problem.unwrap().contains("no background model"));
        assert!(GraXpertEngine.missing().0.contains("PSF_GUARD_GRAXPERT"));
    }

    #[test]
    fn a_graxpert_task_runs_on_a_worker_and_writes_its_result() {
        let folder = tempfile::tempdir().unwrap();
        let (width, height) = (32, 16);
        let program = stand_in(folder.path(), &rising_model(width, height, 1, 0.1, 0.2));
        let tools = crate::remote_work::LocalTools {
            graxpert: Some(program),
            slots: 1,
            ..Default::default()
        };
        let schema = GraXpertEngine.offers(&tools).0.remove(0);
        // A sky with the gradient the stand-in's model has, from 0 to
        // 50 000 ADU.
        let mut data: Vec<f32> = (0..width * height)
            .map(|at| 50_000.0 * (0.1 + 0.2 * (at % width) as f32 / (width - 1) as f32))
            .collect();
        data[0] = 0.0;
        data[width * height - 1] = 50_000.0;
        let image = LinearImage::new(width, height, 1, data).unwrap();
        let work = folder.path().join("task");
        std::fs::create_dir_all(&work).unwrap();
        let input = work.join(INPUT);
        crate::remote_work::rc_astro::write_image(&input, &image).unwrap();
        let request = ExternalToolRequest {
            tool: KEY.into(),
            parameters: vec![(SMOOTHING.to_string(), ExternalParameterValue::Float(0.25))],
            device: None,
        };
        // A setting GraXpert does not have is refused before a task is
        // made.
        let wrong = ExternalToolRequest {
            parameters: vec![("stars".to_string(), ExternalParameterValue::Bool(true))],
            ..request.clone()
        };
        assert!(GraXpertEngine
            .payload(&schema, &wrong, &[], true, 0)
            .is_err());
        let payload = GraXpertEngine
            .payload(&schema, &request, &[], true, 0)
            .unwrap();
        crate::remote_work::execute(
            crate::remote_work::protocol::TaskKind::ProcessingStep,
            serde_json::to_value(crate::remote_work::steps::StepSpec {
                category: Category::Background,
                provider: KEY.into(),
                payload,
            })
            .unwrap(),
            &work,
            crate::remote_work::steps::RunContext {
                inputs: &std::collections::BTreeMap::from([(INPUT.to_string(), input)]),
                output_dir: &work,
                tools: &tools,
                stop: &psf_stacking::concurrency::Stop::new(),
                report: &mut Quiet,
            },
        )
        .unwrap();
        assert!(arguments(folder.path()).contains("-smoothing 0.25 "));
        let processed = crate::remote_work::rc_astro::read_image(&work.join(PROCESSED)).unwrap();
        // The sky is level at the model's mean, on the image's own scale.
        let sky = |x: usize| processed.data[5 * width + x];
        assert!((sky(2) - sky(29)).abs() < 1.0, "{} {}", sky(2), sky(29));
        assert!((sky(10) - 50_000.0 * 0.2).abs() < 1.0, "{}", sky(10));
        // A worker with another GraXpert fails the task.
        let other = ExternalToolSchema {
            cli_version: "1.0.0 bge-ai 1.0.1".into(),
            ..schema
        };
        let refused = run(
            tools.graxpert.as_ref().unwrap(),
            &StepSpec {
                schema: other,
                request,
            },
            &work.join(INPUT),
            &work,
            &|| false,
            &|_| {},
        );
        assert!(refused.unwrap_err().contains("planned with"));
    }
}
