//! The processing tools on this computer, and preparing a picture's store
//! with them, in this program.
//!
//! PSF Studio runs the tools itself: RC-Astro's through the `rc-astro`
//! program, by way of `psf_studio_core::tools`. Stack files, a server's
//! target and Run tools all prepare a store through [`prepare`], with the
//! document's tools run by the same [`LocalHost`] the tool list comes
//! from.

use super::tools::{is_stopped, set_line, Run};
use crate::studio_model::Document;
use psf_studio_core::image_steps::ImageShape;
use psf_studio_core::prepare::{
    picture_document, prepare_store, stacks_of_sources, Prepare, PrepareStack,
};
use psf_studio_core::tools::host::{CancelSignal, LocalHost, LocalTools};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The tools on this computer. rc-astro is looked for once, when Studio
/// starts.
pub(super) fn host() -> Arc<LocalHost> {
    // Seiza's noise, sharpen and star removal models run in this program,
    // each from its model and the ONNX Runtime library in the folder PSF Guard and
    // Studio's Settings both install into, or in the folder of a PSF Guard
    // server on this computer.
    use psf_studio_core::noise_model::{Model, ModelTool};
    // A star removal lists an image's stars and galaxies from the catalogs
    // the rest of Studio reads, which may be a PSF Guard server's folder.
    let mut config = super::settings::noise_config();
    config.star_catalog = super::settings::solve_folder();
    config.object_catalog = super::settings::object_source()
        .given()
        .map(Path::to_path_buf);
    let host = LocalHost::new(&format!("psf-studio-{}", env!("CARGO_PKG_VERSION")));
    Arc::new(Model::ALL.into_iter().fold(host, |host, model| {
        host.with_engine(Box::new(ModelTool::new(config.clone(), model, 0)))
    }))
}

/// A signal that stops a tool once a person stops `run`.
pub(super) fn cancel_of(run: &Arc<Mutex<Run>>) -> CancelSignal {
    let run = run.clone();
    CancelSignal::new(move || is_stopped(&run))
}

/// A run's line for a tool's progress, in the form the progress bar
/// reads: `ha: RC-Astro StarXTerminator (40%)`.
pub(super) fn progress_line(on: &str, tool: &str, fraction: f32) -> String {
    format!("{on}: {tool} ({:.0}%)", fraction.clamp(0.0, 1.0) * 100.0)
}

/// Why the first of `picture`'s processing tools that this computer
/// cannot run cannot run, if there is one: its provider is not installed
/// or not licensed here.
pub(super) fn tool_that_cannot_run(host: &LocalHost, picture: &Document) -> Option<String> {
    use crate::studio_model::{is_tool_step, tool_of, StageKind};
    use psf_studio_core::tools::host::ToolHost;
    picture
        .stage(StageKind::Linear)
        .steps
        .iter()
        .filter(|step| step.enabled)
        .filter_map(|step| {
            if is_tool_step(step) {
                return tool_of(step)?["provider"].as_str();
            }
            // A Background extraction step whose method is a tool, such
            // as GraXpert.
            match &step.kind {
                crate::studio_model::StepKind::Operation { settings, .. }
                    if step.kind.name() == crate::studio_model::flow_operations::BACKGROUND =>
                {
                    psf_studio_core::background_method::tool(settings)?["provider"].as_str()
                }
                _ => None,
            }
        })
        .find_map(|provider| host.schema(provider).err())
}

/// Whether a preparation runs the document's tools when one of them cannot
/// run on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MissingTool {
    /// The preparation fails and says which tool: what Run tools does.
    Fails,
    /// The tools and deconvolutions are left to run later, so a picture
    /// made with tools this computer lacks still opens.
    LeavesTools,
}

/// Prepares the store at `store` from `stacks` for `picture`: the stacks
/// registered, the document's tools and deconvolutions run on `host`,
/// their results kept in `folder`, the picture's sources folder, the
/// backgrounds fitted and the stretches applied. `run` shows what is being
/// done, and a person's Stop ends the tool in hand.
pub(super) fn prepare(
    host: &LocalHost,
    stacks: &[PrepareStack],
    picture: &Document,
    folder: &Path,
    store: &Path,
    missing: MissingTool,
    run: &Arc<Mutex<Run>>,
) -> anyhow::Result<ImageShape> {
    let cancel = cancel_of(run);
    let tools = LocalTools {
        host,
        cache: folder,
        cancel: Some(&cancel),
    };
    // The Seiza star removal model needs the picture's plate solve. A run
    // of the tools fails before any tool runs, and a picture being opened
    // leaves its tools to run later.
    let unsolved = super::calibrate::star_removal_lacks_solve(picture, folder);
    if missing == MissingTool::Fails
        && let Some(why) = &unsolved
    {
        anyhow::bail!("{why}");
    }
    let left = (missing == MissingTool::LeavesTools)
        .then(|| tool_that_cannot_run(host, picture).or(unsolved))
        .flatten();
    let shape = prepare_store(Prepare {
        stacks,
        document: picture,
        tools: left.is_none().then_some(&tools),
        folder,
        output: store,
        calibrate: &|channels| super::calibrate::calibrate(picture, channels, folder),
        // The plate solve kept beside the stacks, for a tool that reads
        // the sky: the Seiza star removal model.
        sky: psf_studio_core::calibration::FirstStack::read(folder)
            .ok()
            .and_then(|first| psf_studio_core::calibration::grid_solution(folder, &first)),
        report: &|text| set_line(run, text.trim()),
        progress: &|channel, tool, fraction| set_line(run, &progress_line(channel, tool, fraction)),
        stopped: &|| is_stopped(run),
    })?;
    if let Some(why) = left {
        set_line(run, &format!("Opened with its tools still to run: {why}"));
    }
    Ok(shape)
}

/// Prepares the picture's store again for its document as saved at
/// `document`, from the stacks its sources folder lists: what Run tools
/// does. The tools that ran before are read from the folder, so only what
/// changed runs.
pub(super) fn prepare_again(
    host: &LocalHost,
    store: &Path,
    document: &Path,
    run: &Arc<Mutex<Run>>,
) -> Result<(), String> {
    prepare_from_sources(host, store, document, MissingTool::Fails, run)
}

/// Prepares a picture's store for its document as saved at `document`,
/// from the stacks its sources folder lists. `missing` says what a tool
/// this computer lacks does: a run of the tools fails, and a picture
/// imported from a workspace opens with its tools still to run.
pub(super) fn prepare_from_sources(
    host: &LocalHost,
    store: &Path,
    document: &Path,
    missing: MissingTool,
    run: &Arc<Mutex<Run>>,
) -> Result<(), String> {
    let said = |error: anyhow::Error| format!("{error:#}");
    let folder = psf_studio_core::tools::host::sources_folder(store);
    let stacks = stacks_of_sources(&folder).map_err(said)?;
    if stacks.is_empty() {
        return Err("the picture's sources folder lists no stacks".to_string());
    }
    let roles: Vec<_> = stacks.iter().map(|stack| stack.role).collect();
    let title = document
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let picture = picture_document(&title, &roles, None, Some(document)).map_err(said)?;
    // A picture opened while the star catalog was missing, or from a
    // server that had no solve of its reference frame, has no plate solve
    // of its first stack. It is solved now, so this run calibrates the
    // colors; a picture that has a solve keeps it.
    let solving = || set_line(run, "Plate solving the first stack");
    match super::calibrate::solve_first_file(&picture, &stacks[0].path, &folder, &solving) {
        Ok(Some(solved)) => set_line(run, &solved),
        Ok(None) => {}
        Err(why) => set_line(run, &format!("Not plate solved: {why}")),
    }

    prepare(host, &stacks, &picture, &folder, store, missing, run)
        .map(|_| ())
        .map_err(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_this_computer_lacks_is_found_before_a_picture_is_prepared() {
        use crate::studio_model::{tool_step, StageKind};
        let host = LocalHost::with_rc_astro(None);
        let mut picture = Document::new("test");
        assert_eq!(tool_that_cannot_run(&host, &picture), None);
        let star_removal =
            tool_step(serde_json::json!({ "provider": "sxt", "parameters": {} })).for_band("red");
        let id = star_removal.id;
        picture
            .insert_step(StageKind::Linear, usize::MAX, star_removal)
            .unwrap();
        let why = tool_that_cannot_run(&host, &picture).unwrap();
        assert!(why.contains("rc-astro program was not found"), "{why}");
        // A tool that is turned off is not asked for.
        picture.set_step_enabled(id, false);
        assert_eq!(tool_that_cannot_run(&host, &picture), None);
    }

    #[test]
    fn a_background_extraction_by_graxpert_is_found_when_graxpert_is_missing() {
        use crate::studio_model::{flow_operations, tool_step, StageKind};
        use psf_studio_core::background_method::{set_method, Method};
        // A host with no GraXpert.
        let host = LocalHost::with_rc_astro(None);
        let mut picture = Document::new("test");
        // GraXpert as a tool makes a Background extraction step with
        // GraXpert as its method.
        let step = tool_step(serde_json::json!({ "provider": "graxpert", "parameters": {} }))
            .for_band("red");
        assert_eq!(step.kind.name(), flow_operations::BACKGROUND);
        let id = step.id;
        picture
            .insert_step(StageKind::Linear, usize::MAX, step)
            .unwrap();
        let why = tool_that_cannot_run(&host, &picture).unwrap();
        assert!(why.contains("GraXpert was not found"), "{why}");
        // Seiza's own methods need no tool.
        let mut settings = match &picture.step(id).unwrap().1.kind {
            crate::studio_model::StepKind::Operation { settings, .. } => settings.clone(),
            crate::studio_model::StepKind::Heal { .. } => unreachable!(),
        };
        set_method(&mut settings, Method::Multiscale);
        picture.set_step_settings(id, settings);
        assert_eq!(tool_that_cannot_run(&host, &picture), None);
    }

    #[test]
    fn a_tool_s_progress_reads_as_the_progress_bar_expects() {
        assert_eq!(
            progress_line("ha", "RC-Astro StarXTerminator", 0.404),
            "ha: RC-Astro StarXTerminator (40%)"
        );
        assert_eq!(
            progress_line("picture", "Tool", 7.0),
            "picture: Tool (100%)"
        );
    }
}
