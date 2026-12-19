//! Tests of the quick lane, stopping, and preparing a composition at its turn.

use super::*;
use crate::server::state::AppState;
// Only the tests that run the stand-in rc-astro use these two.
#[cfg(unix)]
use crate::server::stack_preview::color::identity::color_rc_astro_chain_ids;
use crate::server::stack_preview::color::storage::{color_input_manifest_path, write_json_atomic};
use crate::server::stack_preview::color::tests::*;
use crate::server::stack_preview::color::*;
#[cfg(unix)]
use psf_guard_workers::workers::Workers;
// Only the tests that run the stand-in rc-astro use it.
#[cfg(unix)]
use psf_guard_workers::workers::rc_astro::RcAstroRunner;

#[test]
fn a_stopped_color_composition_stops_at_its_next_check() {
    let stop = ColorStop {
        cancel: Stop::new(),
    };
    assert!(stop.check().is_ok());
    stop.cancel.request();
    assert_eq!(stop.check(), Err(COLOR_STOPPED.to_string()));
}

/// A composition about to queue: `deconvolve` asks for deconvolution of
/// the red channel, `rc_astro` gives it an RC-Astro chain, and
/// `linear_input_id` names its prepared inputs.
fn prepared_color(
    stack_root: &FsPath,
    job_id: &str,
    deconvolve: bool,
    rc_astro: bool,
    linear_input_id: Option<&str>,
) -> PreparedColorJob {
    let mut public = running_color_job(job_id, StackJobState::Queued);
    public.phase = "Waiting for color processor".into();
    public.linear_input_id = linear_input_id.map(str::to_string);
    if deconvolve {
        let mut processing = StackColorProcessing::default();
        processing.input_deconvolutions.insert(
            StackColorRole::Red,
            seiza_deconvolution::DeconvolutionConfig::conservative(3.1),
        );
        public.processing = Some(processing);
        public
            .input_deconvolution_ids
            .insert(StackColorRole::Red, "d".repeat(64));
    }
    let mut rc_astro_chains = BTreeMap::new();
    if rc_astro {
        rc_astro_chains.insert(StackColorRole::Red, vec!["blurxterminator".to_string()]);
    }
    PreparedColorJob {
        comet_join: None,
        stars_plan: None,
        public,
        stack_root: stack_root.to_path_buf(),
        background_regions: BTreeMap::new(),
        rc_astro_schemas: BTreeMap::new(),
        rc_astro_chains,
        color_rc_astro: ColorRcAstroPlan::default(),
        color_calibration: None,
    }
}

/// A whole cache of prepared inputs for a composition with no channels.
fn write_cached_inputs(root: &FsPath, input_id: &str) {
    let cached = CachedColorInputs {
        raw_linear: false,
        schema_version: COLOR_INPUT_CACHE_VERSION,
        input_id: input_id.into(),
        roles: Vec::new(),
        registered_transforms: BTreeMap::new(),
        resolved_backgrounds: BTreeMap::new(),
        background_protection_fallbacks: BTreeMap::new(),
        resolved_deconvolutions: BTreeMap::new(),
        resolved_rc_astro: BTreeMap::new(),
        normalized_spans: BTreeMap::new(),
    };
    write_json_atomic(&color_input_manifest_path(root, input_id), &cached).unwrap();
}

#[test]
fn a_composition_runs_quickly_unless_it_prepares_inputs_at_length() {
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    assert!(prepared_color(root, "plain", false, false, Some("inputs")).runs_quickly());
    assert!(prepared_color(root, "legacy", false, false, None).runs_quickly());
    assert!(!prepared_color(root, "deconvolve", true, false, Some("inputs")).runs_quickly());
    assert!(!prepared_color(root, "rc-astro", false, true, Some("inputs")).runs_quickly());
    // A manifest that does not read as this version's cache is no cache.
    let manifest = color_input_manifest_path(root, "inputs");
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    std::fs::write(&manifest, b"{}").unwrap();
    assert!(!prepared_color(root, "deconvolve", true, false, Some("inputs")).runs_quickly());
    // Once those inputs are prepared and cached whole, reusing them is quick.
    write_cached_inputs(root, "inputs");
    assert!(prepared_color(root, "deconvolve", true, false, Some("inputs")).runs_quickly());
    assert!(prepared_color(root, "rc-astro", false, true, Some("inputs")).runs_quickly());
    // RC-Astro on the color channels runs at length until its result is
    // cached, whatever the inputs.
    let mut color_tools = prepared_color(root, "color", false, false, Some("inputs"));
    let nxt: crate::server::stack_preview::rc_astro::RcAstroProcessing =
        serde_json::from_value(serde_json::json!({"steps": [{"tool": "nxt"}]})).unwrap();
    color_tools.public.processing = Some(StackColorProcessing {
        color_rc_astro: Some(nxt),
        ..StackColorProcessing::default()
    });
    color_tools.color_rc_astro.chain = vec!["9".repeat(64)];
    assert!(!color_tools.runs_quickly());
}

#[cfg(unix)]
#[test]
fn a_composition_whose_color_channel_tools_are_cached_runs_quickly() {
    let _tool = crate::server::stack_preview::rc_astro::test_tool::install(false);
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let nxt: crate::server::stack_preview::rc_astro::RcAstroProcessing =
        serde_json::from_value(serde_json::json!({"steps": [{"tool": "nxt"}]})).unwrap();
    let schemas =
        crate::server::stack_preview::rc_astro::schemas_for(&Workers::default(), &nxt).unwrap();
    let chain = color_rc_astro_chain_ids("db", "inputs", RGB_ROLES, &nxt, &schemas).unwrap();
    write_cached_inputs(root, "inputs");
    let mut prepared = prepared_color(root, "color", false, false, Some("inputs"));
    prepared.public.processing = Some(StackColorProcessing {
        color_rc_astro: Some(nxt.clone()),
        ..StackColorProcessing::default()
    });
    prepared.color_rc_astro = ColorRcAstroPlan {
        chain: chain.clone(),
        schemas: schemas.clone(),
    };
    assert!(!prepared.runs_quickly());
    crate::server::stack_preview::rc_astro::apply_rc_astro(
        RcAstroRunner {
            workers: &Workers::default(),
            person: true,
        },
        psf_studio_core::tools::chain::ChainSteps {
            stack_root: root,
            chain_ids: &chain,
            config: &nxt,
            schemas: &schemas,
        },
        &LinearImage::new(2, 2, 3, vec![0.5; 12]).unwrap(),
        &[],
        &mut |_, _| {},
        None,
        &mut || Ok(()),
    )
    .unwrap();
    assert!(prepared.runs_quickly());
}

#[test]
fn a_composition_whose_channel_tools_a_card_ran_runs_quickly() {
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let prepared = prepared_color(root, "deconvolve", true, false, Some("unprepared"));
    assert!(!prepared.runs_quickly());
    // The channel card deconvolved the same stack with the same settings.
    let request = seiza_deconvolution::DeconvolutionConfig::conservative(3.1);
    crate::server::stack_preview::stretch::store_deconvolution(
        root,
        &"d".repeat(64),
        &LinearImage::new(2, 2, 1, vec![1.0; 4]).unwrap(),
        &[],
        &crate::server::stack_preview::stretch::StackDeconvolutionResult {
            config: request,
            channels: Vec::new(),
        },
    )
    .unwrap();
    assert!(prepared_color(root, "deconvolve", true, false, Some("unprepared")).runs_quickly());
    // Other settings are another result, still to compute.
    let mut retuned = prepared_color(root, "deconvolve", true, false, Some("unprepared"));
    retuned
        .public
        .processing
        .as_mut()
        .unwrap()
        .input_deconvolutions
        .insert(
            StackColorRole::Red,
            seiza_deconvolution::DeconvolutionConfig::conservative(2.0),
        );
    assert!(!retuned.runs_quickly());
}

#[test]
fn a_running_quick_composition_is_not_named_as_holding_the_worker() {
    let manager = crate::server::stack_preview::StackPreviewManager::<AppState>::new();
    let running = running_color_job(&"c".repeat(64), StackJobState::Running);
    assert!(manager.insert_color(running.clone()));
    assert_eq!(
        manager.worker_holder("other").as_deref(),
        Some("the color composition of Color target · SHO")
    );
    // In the quick lane's line, it does not hold the worker.
    let quick = psf_guard_core::job_line::testing::entry(
        &running.job_id,
        crate::server::stack_preview::Lane::Quick,
        psf_stacking::concurrency::Stop::new(),
    );
    assert!(manager.line.submit(quick, None).is_ok());
    assert_eq!(manager.worker_holder("other"), None);
    manager.line.remove(&running.job_id);
    assert!(manager.worker_holder("other").is_some());
}

#[test]
fn the_quick_lane_is_for_a_persons_composition_whose_inputs_no_one_else_prepares() {
    let cache = tempfile::tempdir().unwrap();
    let state = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    let quick = prepared_color(cache.path(), &"a".repeat(64), false, false, Some("inputs"));
    assert!(takes_quick_lane(&state, &quick));
    // An automatic composition follows its builds in the line.
    let mut automatic = prepared_color(cache.path(), &"b".repeat(64), false, false, Some("inputs"));
    automatic.public.automatic = true;
    assert!(!takes_quick_lane(&state, &automatic));
    // Another composition preparing the same inputs sends it to the line,
    // so the two never write them at once.
    assert!(state
        .jobs
        .stack_previews
        .insert_color(automatic.public.clone()));
    assert!(!takes_quick_lane(&state, &quick));
    // Once those inputs are cached, it only reads them.
    write_cached_inputs(cache.path(), "inputs");
    assert!(takes_quick_lane(&state, &quick));
}

#[test]
fn a_composition_that_cannot_be_prepared_at_its_turn_fails_with_why() {
    let cache = tempfile::tempdir().unwrap();
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let previewed = prepared_color(cache.path(), &"e".repeat(64), false, false, None);
    assert!(state
        .jobs
        .stack_previews
        .insert_color(previewed.public.clone()));
    let spec = ColorRequest {
        job_id: previewed.public.job_id.clone(),
        database_id: "removed".into(),
        project_id: previewed.public.project_id,
        request: test_request(),
    };
    assert!(prepare_color_at_turn(&spec, &state, &Stop::new()).is_none());
    let job = state.jobs.stack_previews.get_color(&spec.job_id).unwrap();
    assert_eq!(job.state, StackJobState::Failed);
    assert_eq!(job.phase, "Could not be prepared");
    assert_eq!(
        job.error.as_deref(),
        Some("The database was removed while the composition waited")
    );
}

fn test_request() -> StackColorRequest {
    serde_json::from_value(serde_json::json!({"target_id": 1, "kind": "rgb"})).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_composition_stopped_while_it_waits_for_the_quick_lane_ends_there() {
    let cache = tempfile::tempdir().unwrap();
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    // Another composition holds the quick lane.
    let busy = state.jobs.stack_previews.line.try_reserve_quick().unwrap();
    let waiting = prepared_color(cache.path(), &"d".repeat(64), false, false, Some("inputs"));
    let job_id = waiting.public.job_id.clone();
    assert!(state
        .jobs
        .stack_previews
        .insert_color(waiting.public.clone()));
    let origin = crate::server::stack_preview::processing_queue::test_origin("waiting");
    assert!(enqueue_color_job(
        Arc::clone(&state),
        waiting,
        &test_request(),
        origin,
        None
    ));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(
        state.jobs.stack_previews.get_color(&job_id).unwrap().state,
        StackJobState::Queued
    );
    assert!(state.jobs.stack_previews.request_cancel(&job_id));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while state.jobs.stack_previews.get_color(&job_id).unwrap().state != StackJobState::Cancelled {
        assert!(
            std::time::Instant::now() < deadline,
            "the stop never reached it"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!state.jobs.stack_previews.is_quick(&job_id));
    drop(busy);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quick_composition_runs_while_a_build_holds_the_worker() {
    let cache = tempfile::tempdir().unwrap();
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    // A build holds the stack worker.
    let busy = state.jobs.stack_previews.line.reserve_main().await;
    let quick = prepared_color(cache.path(), &"a".repeat(64), false, false, Some("inputs"));
    let slow = prepared_color(cache.path(), &"b".repeat(64), true, false, Some("other"));
    for prepared in [&quick, &slow] {
        assert!(state
            .jobs
            .stack_previews
            .insert_color(prepared.public.clone()));
    }
    let origin = |id: &str| crate::server::stack_preview::processing_queue::test_origin(id);
    enqueue_color_job(
        Arc::clone(&state),
        quick,
        &test_request(),
        origin("quick"),
        None,
    );
    enqueue_color_job(
        Arc::clone(&state),
        slow,
        &test_request(),
        origin("slow"),
        None,
    );
    // The quick one starts at once. Its database is not configured, so it
    // ends there; what matters is that it did not wait for the build.
    let quick_id = "a".repeat(64);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while state
        .jobs
        .stack_previews
        .get_color(&quick_id)
        .is_some_and(|job| job.state == StackJobState::Queued)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the quick composition never started"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(state.jobs.stack_previews.line_position(&quick_id), None);
    // The deconvolving one waits in the build line.
    let slow_id = "b".repeat(64);
    assert_eq!(state.jobs.stack_previews.line_position(&slow_id), Some(0));
    assert_eq!(
        state.jobs.stack_previews.get_color(&slow_id).unwrap().state,
        StackJobState::Queued
    );
    assert!(state.jobs.stack_previews.request_cancel(&slow_id));
    drop(busy);
}
