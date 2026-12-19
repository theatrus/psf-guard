//! Tests of a composition's channel tools and its RC-Astro chain.

use super::*;
use crate::server::stack_preview::color::sources::color_artifacts_exist;
use crate::server::stack_preview::color::storage::color_input_fits_path;
use crate::server::stack_preview::color::tests::*;
use crate::server::stack_preview::color::*;
use crate::server::state::AppState;

// Only the tests that run the stand-in rc-astro use the imports below. Those
// tests are Unix only.
#[cfg(unix)]
use crate::server::stack_preview::color::identity::{channel_tools, color_rc_astro_chain_ids};
#[cfg(unix)]
use crate::server::stack_preview::color::progress::color_progress;
#[cfg(unix)]
use crate::server::stack_preview::color::storage::persist_latest_color;
#[cfg(unix)]
use psf_guard_workers::workers::rc_astro::RcAstroRunner;
#[cfg(unix)]
use psf_guard_workers::workers::Workers;
#[cfg(unix)]
use psf_stacking::concurrency::Stop;

#[test]
fn a_color_build_runs_channel_tools_before_registration_and_shares_them() {
    use StackColorRole::{Blue, Green, Red};
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let (red, green, blue) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
    star_stack(root, &red, (0, 0), 100.0, 0);
    // Green's stack has an uncovered strip down its left edge, as an
    // oriented stack can.
    star_stack(root, &green, (3, 2), 110.0, 10);
    star_stack(root, &blue, (1, 4), 90.0, 0);
    let deconvolution = seiza_deconvolution::DeconvolutionConfig::conservative(2.0);
    let sources = vec![
        channel(Red, "R", &red, false),
        channel(Green, "G", &green, false),
        channel(Blue, "B", &blue, false),
    ];
    let card_id = |source: &StackColorSource| {
        crate::server::stack_preview::stretch::deconvolution_cache_id(
            "db",
            &crate::server::stack_preview::stretch::mono_source_key(
                &source.job_id,
                source.group_index,
            ),
            &source.artifact_revision,
            &deconvolution,
        )
        .unwrap()
    };

    // Blue's card deconvolved its stack first, the way the card does.
    let blue_stack = psf_studio_core::image_io::open_linear_frame(
        crate::server::stack_preview::fits_path(root, &blue, 0),
    )
    .unwrap();
    let (restored, blue_card) = crate::server::stack_preview::stretch::apply_deconvolution(
        &blue_stack.image,
        deconvolution,
    )
    .unwrap();
    crate::server::stack_preview::stretch::store_deconvolution(
        root,
        &card_id(&sources[2]),
        &restored,
        &blue_stack.headers,
        &blue_card,
    )
    .unwrap();

    // The first build deconvolves Red's and Green's own stacks into
    // their cards' caches, and reads Blue's.
    let mut processing = extracted(1.0);
    for role in [Red, Green, Blue] {
        processing.input_deconvolutions.insert(role, deconvolution);
    }
    let input_id = "e".repeat(64);
    let first = compose_rgb(
        &state,
        root,
        &sources,
        processing,
        (&"a".repeat(64), &input_id),
        &BTreeMap::new(),
    );
    assert_eq!(
        phase_label(&first, StackColorProgressPhase::DeconvolvingInputs),
        "Reusing B deconvolution"
    );
    assert_eq!(
        serde_json::to_value(&first.resolved_input_deconvolutions[&Blue]).unwrap(),
        serde_json::to_value(&blue_card).unwrap()
    );
    for source in &sources[..2] {
        assert!(crate::server::stack_preview::stretch::deconvolution_cached(
            root,
            &card_id(source),
            deconvolution
        ));
    }
    // Registration measured on the stacks as they came still finds each
    // channel's shift from Red.
    let shift = |job: &StackColorJob, role| {
        let transform = job
            .sources
            .iter()
            .find(|source| source.role == role)
            .and_then(|source| source.registration_transform)
            .unwrap();
        (transform.translation_x, transform.translation_y)
    };
    let (gx, gy) = shift(&first, Green);
    assert!(
        (gx.abs() - 3.0).abs() < 0.2 && (gy.abs() - 2.0).abs() < 0.2,
        "{gx} {gy}"
    );
    let (bx, by) = shift(&first, Blue);
    assert!(
        (bx.abs() - 1.0).abs() < 0.2 && (by.abs() - 4.0).abs() < 0.2,
        "{bx} {by}"
    );
    assert!(color_artifacts_exist(root, &first.job_id));

    // Green's uncovered strip stays a gap through deconvolution and
    // alignment, near the left edge; the middle of the field is data.
    let green_input =
        psf_studio_core::image_io::open_linear_frame(color_input_fits_path(root, &input_id, Green))
            .unwrap()
            .image;
    let (width, height) = (green_input.width, green_input.height);
    let gaps: Vec<(usize, usize)> = green_input
        .data
        .iter()
        .enumerate()
        .filter(|(_, value)| !value.is_finite())
        .map(|(index, _)| (index % width, index / width))
        .collect();
    assert!(gaps.iter().any(|&(x, _)| (8..16).contains(&x)));
    assert!(
        gaps.iter()
            .all(|&(x, y)| x < 16 || x + 6 >= width || y < 6 || y + 6 >= height),
        "a gap left the edges: {:?}",
        gaps.iter()
            .find(|&&(x, y)| !(x < 16 || x + 6 >= width || y < 6 || y + 6 >= height))
    );
    let row = green_input.height / 2;
    assert!(green_input.data[row * width + 16..row * width + width - 16]
        .iter()
        .all(|value| value.is_finite()));

    // Other background settings fit after the tools: the next build
    // reads Red's deconvolution back instead of running it again.
    let mut processing = extracted(0.5);
    processing.input_deconvolutions.insert(Red, deconvolution);
    let second = compose_rgb(
        &state,
        root,
        &sources,
        processing,
        (&"b".repeat(64), &"f".repeat(64)),
        &BTreeMap::new(),
    );
    assert_eq!(
        phase_label(&second, StackColorProgressPhase::DeconvolvingInputs),
        "Reusing R deconvolution"
    );
    assert_eq!(
        serde_json::to_value(&second.resolved_input_deconvolutions[&Red]).unwrap(),
        serde_json::to_value(&first.resolved_input_deconvolutions[&Red]).unwrap()
    );
    assert_eq!(
        phase_label(&second, StackColorProgressPhase::AligningSources),
        "Aligning B to R"
    );
}

#[cfg(unix)]
#[test]
fn one_rc_astro_run_serves_a_color_build_and_the_channel_card() {
    use StackColorRole::{Blue, Green, Red};
    let tool = crate::server::stack_preview::rc_astro::test_tool::install(false);
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let (red, green, blue) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
    star_stack(root, &red, (0, 0), 100.0, 0);
    star_stack(root, &green, (2, 1), 110.0, 0);
    star_stack(root, &blue, (1, 2), 90.0, 0);
    let sources = vec![
        channel(Red, "R", &red, false),
        channel(Green, "G", &green, false),
        channel(Blue, "B", &blue, false),
    ];
    let bxt: crate::server::stack_preview::rc_astro::RcAstroProcessing =
        serde_json::from_value(serde_json::json!({"steps": [{"tool": "bxt"}]})).unwrap();
    let schemas = BTreeMap::from([(
        Red,
        crate::server::stack_preview::rc_astro::schemas_for(&Workers::default(), &bxt).unwrap(),
    )]);
    let with_bxt = |strength| {
        let mut processing = extracted(strength);
        processing.input_rc_astro.insert(Red, bxt.clone());
        processing
    };

    // The color build runs BlurXTerminator on Red's own stack.
    let first = compose_rgb(
        &state,
        root,
        &sources,
        with_bxt(1.0),
        (&"a".repeat(64), &"e".repeat(64)),
        &schemas,
    );
    assert_eq!(tool.invocations(), 1);
    assert!(first.resolved_input_rc_astro.contains_key(&Red));

    // The card runs the same chain on the same stack: it reads the
    // result, and the tool does not start again.
    let red_stack = psf_studio_core::image_io::open_linear_frame(
        crate::server::stack_preview::fits_path(root, &red, 0),
    )
    .unwrap();
    let card_chain = crate::server::stack_preview::rc_astro::rc_astro_chain_ids(
        "db",
        &crate::server::stack_preview::stretch::mono_source_key(&red, 0),
        &sources[0].artifact_revision,
        &bxt,
        &schemas[&Red],
        None,
    )
    .unwrap();
    assert_eq!(first.input_rc_astro_ids[&Red], *card_chain.last().unwrap());
    crate::server::stack_preview::rc_astro::apply_rc_astro(
        RcAstroRunner {
            workers: &Workers::default(),
            person: true,
        },
        psf_studio_core::tools::chain::ChainSteps {
            stack_root: root,
            chain_ids: &card_chain,
            config: &bxt,
            schemas: &schemas[&Red],
        },
        &red_stack.image,
        &red_stack.headers,
        &mut |_, _| {},
        None,
        &mut || Ok(()),
    )
    .unwrap();
    assert_eq!(tool.invocations(), 1);

    // Another background setting: the next build reads it too.
    compose_rgb(
        &state,
        root,
        &sources,
        with_bxt(0.5),
        (&"b".repeat(64), &"f".repeat(64)),
        &schemas,
    );
    assert_eq!(tool.invocations(), 1);
}

#[cfg(unix)]
#[test]
fn rc_astro_on_the_color_channels_runs_once_for_any_stretch() {
    use StackColorRole::{Blue, Green, Red};
    let tool = crate::server::stack_preview::rc_astro::test_tool::install(false);
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let (red, green, blue) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
    star_stack(root, &red, (0, 0), 100.0, 0);
    star_stack(root, &green, (2, 1), 110.0, 0);
    star_stack(root, &blue, (1, 2), 90.0, 0);
    let sources = vec![
        channel(Red, "R", &red, false),
        channel(Green, "G", &green, false),
        channel(Blue, "B", &blue, false),
    ];
    let tools: crate::server::stack_preview::rc_astro::RcAstroProcessing =
        serde_json::from_value(serde_json::json!({"steps": [{"tool": "nxt"}, {"tool": "bxt"}]}))
            .unwrap();
    let identity = crate::server::stack_preview::stretch::StackStretchRequest {
        model: seiza_stretch::StretchModel::Identity,
        color_strategy: seiza_stretch::ColorStrategy::Linked,
    };
    let processing = |color_rc_astro: Option<_>, output_stretches: Vec<_>| {
        let mut processing = extracted(1.0);
        processing.color_rc_astro = color_rc_astro;
        processing.output_stretches = output_stretches;
        processing
    };
    let input_id = "e".repeat(64);

    let plain = compose_rgb(
        &state,
        root,
        &sources,
        processing(None, Vec::new()),
        (&"a".repeat(64), &input_id),
        &BTreeMap::new(),
    );
    assert_eq!(tool.invocations(), 0);
    assert_eq!(
        phase_label(&plain, StackColorProgressPhase::RcAstroColor),
        "RC-Astro on the color channels skipped (off)"
    );

    // BlurXTerminator, then NoiseXTerminator, on the three channels as
    // one image.
    let first = compose_rgb(
        &state,
        root,
        &sources,
        processing(Some(tools.clone()), Vec::new()),
        (&"b".repeat(64), &input_id),
        &BTreeMap::new(),
    );
    assert_eq!(tool.invocations_log(), "bxt\nnxt\n");
    let result = first.resolved_color_rc_astro.as_ref().unwrap();
    assert_eq!(
        result
            .result
            .steps
            .iter()
            .map(|step| step.tool.as_str())
            .collect::<Vec<_>>(),
        ["bxt", "nxt"]
    );
    assert!(result.stars_fits_url.is_none());
    let id = first.color_rc_astro_id.as_deref().unwrap();
    assert!(result.fits_url.ends_with(&format!("/rc-astro/{id}/fits")));
    let processed = psf_studio_core::image_io::open_linear_frame(
        crate::server::stack_preview::rc_astro::rc_astro_fits_path(root, id),
    )
    .unwrap()
    .image;
    assert_eq!(processed.channels, 3);

    // The stand-in returns its input, so each channel comes back where
    // it went in and the composition matches the one without tools.
    // Seiza's exchange (version 4) hands an image on 0 to 1 to a tool
    // with the few samples above 1 at 1, as PixInsight clamps them, so
    // those come back at 1.
    let read = |job: &StackColorJob| {
        psf_studio_core::image_io::open_linear_frame(color_fits_path(root, &job.job_id))
            .unwrap()
            .image
    };
    let (without, with) = (read(&plain), read(&first));
    assert_eq!(without.data.len(), with.data.len());
    for (left, right) in without.data.iter().zip(&with.data) {
        let expected = left.min(1.0);
        assert!(
            (left.is_nan() && right.is_nan()) || (expected - right).abs() <= 1e-5,
            "{left} != {right}"
        );
    }

    // Another output stretch reads the same prepared channels, so the
    // tools do not run again.
    let restretched = compose_rgb(
        &state,
        root,
        &sources,
        processing(Some(tools.clone()), vec![identity]),
        (&"c".repeat(64), &input_id),
        &BTreeMap::new(),
    );
    assert_eq!(tool.invocations(), 2);
    assert_eq!(restretched.color_rc_astro_id.as_deref(), Some(id));
    assert!(restretched.resolved_color_rc_astro.is_some());
    assert_eq!(
        phase_label(&restretched, StackColorProgressPhase::RcAstroColor),
        "Reused RC-Astro on the color channels"
    );

    // The reused result composes to the same pixels as the run that made
    // it.
    let again = compose_rgb(
        &state,
        root,
        &sources,
        processing(Some(tools.clone()), Vec::new()),
        (&"d".repeat(64), &input_id),
        &BTreeMap::new(),
    );
    assert_eq!(tool.invocations(), 2);
    let (made, reused) = (read(&first), read(&again));
    for (left, right) in made.data.iter().zip(&reused.data) {
        assert!(
            (left.is_nan() && right.is_nan()) || left == right,
            "{left} != {right}"
        );
    }

    // The janitor keeps the result while a kept build lists it, and the
    // build is out of date once it is gone.
    persist_latest_color(root, &again).unwrap();
    assert!(latest_color_rc_astro_ids(root).contains(&id.to_string()));
    assert!(color_job_artifacts_exist(root, &again));
    std::fs::remove_file(crate::server::stack_preview::rc_astro::rc_astro_fits_path(
        root, id,
    ))
    .unwrap();
    assert!(!color_job_artifacts_exist(root, &again));
}

#[cfg(unix)]
#[test]
fn a_palette_without_sii_sends_oiii_twice_and_keeps_one() {
    use StackColorRole::{Ha, Oiii, Sii};
    assert_eq!(
        color_channel_roles(
            StackColorKind::Narrowband,
            Some(StackNarrowbandPalette::Hoo)
        ),
        [Ha, Oiii, Oiii]
    );
    assert_eq!(
        color_channel_roles(
            StackColorKind::Narrowband,
            Some(StackNarrowbandPalette::Sho)
        ),
        [Ha, Oiii, Sii]
    );
    assert_eq!(color_channel_roles(StackColorKind::Lrgb, None), RGB_ROLES);

    let _tool = crate::server::stack_preview::rc_astro::test_tool::install(false);
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let mut job = running_color_job(&"d".repeat(64), StackJobState::Running);
    job.kind = StackColorKind::Narrowband;
    job.palette = Some(StackNarrowbandPalette::Hoo);
    let nxt: crate::server::stack_preview::rc_astro::RcAstroProcessing =
        serde_json::from_value(serde_json::json!({"steps": [{"tool": "nxt"}]})).unwrap();
    job.progress = color_progress(
        2,
        Some(&StackColorProcessing {
            color_rc_astro: Some(nxt.clone()),
            ..StackColorProcessing::default()
        }),
    );
    assert!(state.jobs.stack_previews.insert_color(job.clone()));
    let schemas =
        crate::server::stack_preview::rc_astro::schemas_for(&Workers::default(), &nxt).unwrap();
    let plan = ColorRcAstroPlan {
        chain: color_rc_astro_chain_ids(
            "db",
            &"e".repeat(64),
            color_channel_roles(job.kind, job.palette),
            &nxt,
            &schemas,
        )
        .unwrap(),
        schemas,
    };
    let plane = |offset: f32| {
        LinearImage::new(
            4,
            3,
            1,
            (0..12).map(|i| offset + i as f32 / 100.0).collect(),
        )
        .unwrap()
    };
    let mut images = BTreeMap::from([(Ha, plane(0.1)), (Oiii, plane(0.5))]);
    let before = images.clone();
    run_color_rc_astro(
        &Workers::default(),
        ColorStep {
            job: &job,
            stack_root: root,
            progress: &ColorProgressTracker {
                state: &state,
                job_id: &job.job_id,
            },
            stop: &ColorStop {
                cancel: Stop::new(),
            },
        },
        &plan,
        &nxt,
        &mut images,
        &[],
    )
    .unwrap();
    assert_eq!(images.keys().copied().collect::<Vec<_>>(), [Ha, Oiii]);
    for role in [Ha, Oiii] {
        for (left, right) in before[&role].data.iter().zip(&images[&role].data) {
            assert!((left - right).abs() <= 1e-6, "{role:?}: {left} != {right}");
        }
    }

    // RGB sends R, G and B, each back where it came from.
    use StackColorRole::{Blue, Green, Red};
    let mut rgb_job = running_color_job(&"f".repeat(64), StackJobState::Running);
    rgb_job.kind = StackColorKind::Rgb;
    rgb_job.palette = None;
    rgb_job.progress = job.progress.clone();
    assert!(state.jobs.stack_previews.insert_color(rgb_job.clone()));
    let schemas =
        crate::server::stack_preview::rc_astro::schemas_for(&Workers::default(), &nxt).unwrap();
    let plan = ColorRcAstroPlan {
        chain: color_rc_astro_chain_ids("db", &"0".repeat(64), RGB_ROLES, &nxt, &schemas).unwrap(),
        schemas,
    };
    let mut images = BTreeMap::from([(Red, plane(0.1)), (Green, plane(0.4)), (Blue, plane(0.7))]);
    let before = images.clone();
    run_color_rc_astro(
        &Workers::default(),
        ColorStep {
            job: &rgb_job,
            stack_root: root,
            progress: &ColorProgressTracker {
                state: &state,
                job_id: &rgb_job.job_id,
            },
            stop: &ColorStop {
                cancel: Stop::new(),
            },
        },
        &plan,
        &nxt,
        &mut images,
        &[],
    )
    .unwrap();
    for role in RGB_ROLES {
        for (left, right) in before[&role].data.iter().zip(&images[&role].data) {
            assert!((left - right).abs() <= 1e-6, "{role:?}: {left} != {right}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_color_build_reads_the_rc_astro_result_its_channel_card_stored() {
    use StackColorRole::{Blue, Green, Red};
    let tool = crate::server::stack_preview::rc_astro::test_tool::install(false);
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let (red, green, blue) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
    star_stack(root, &red, (0, 0), 100.0, 0);
    star_stack(root, &green, (2, 1), 110.0, 0);
    star_stack(root, &blue, (1, 2), 90.0, 0);
    let sources = vec![
        channel(Red, "R", &red, false),
        channel(Green, "G", &green, false),
        channel(Blue, "B", &blue, false),
    ];
    let bxt: crate::server::stack_preview::rc_astro::RcAstroProcessing =
        serde_json::from_value(serde_json::json!({"steps": [{"tool": "bxt"}]})).unwrap();
    let schemas = BTreeMap::from([(
        Green,
        crate::server::stack_preview::rc_astro::schemas_for(&Workers::default(), &bxt).unwrap(),
    )]);

    // Green's card runs BlurXTerminator on its stack first.
    let green_stack = psf_studio_core::image_io::open_linear_frame(
        crate::server::stack_preview::fits_path(root, &green, 0),
    )
    .unwrap();
    let card_chain = crate::server::stack_preview::rc_astro::rc_astro_chain_ids(
        "db",
        &crate::server::stack_preview::stretch::mono_source_key(&green, 0),
        &sources[1].artifact_revision,
        &bxt,
        &schemas[&Green],
        None,
    )
    .unwrap();
    crate::server::stack_preview::rc_astro::apply_rc_astro(
        RcAstroRunner {
            workers: &Workers::default(),
            person: true,
        },
        psf_studio_core::tools::chain::ChainSteps {
            stack_root: root,
            chain_ids: &card_chain,
            config: &bxt,
            schemas: &schemas[&Green],
        },
        &green_stack.image,
        &green_stack.headers,
        &mut |_, _| {},
        None,
        &mut || Ok(()),
    )
    .unwrap();
    assert_eq!(tool.invocations(), 1);

    // A color build with the same settings on Green's own stack reads
    // the card's result.
    let mut processing = extracted(1.0);
    processing.input_rc_astro.insert(Green, bxt.clone());
    let build = compose_rgb(
        &state,
        root,
        &sources,
        processing,
        (&"a".repeat(64), &"e".repeat(64)),
        &schemas,
    );
    assert_eq!(tool.invocations(), 1);
    let id = card_chain.last().unwrap();
    assert_eq!(build.input_rc_astro_ids[&Green], *id);
    assert_eq!(
        build.resolved_input_rc_astro[&Green].fits_url,
        format!(
            "/api/db/{}/stack-previews/rc-astro/{id}/fits",
            build.database_id
        )
    );
}

#[cfg(unix)]
#[test]
fn a_composition_whose_rc_astro_chain_a_card_finished_runs_quickly_and_deconvolves_nothing() {
    use StackColorRole::{Blue, Green, Red};
    let tool = crate::server::stack_preview::rc_astro::test_tool::install(false);
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(AppState::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let (red, green, blue) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
    star_stack(root, &red, (0, 0), 100.0, 0);
    star_stack(root, &green, (2, 1), 110.0, 0);
    star_stack(root, &blue, (1, 2), 90.0, 0);
    let sources = vec![
        channel(Red, "R", &red, false),
        channel(Green, "G", &green, false),
        channel(Blue, "B", &blue, false),
    ];
    let deconvolution = seiza_deconvolution::DeconvolutionConfig::conservative(2.0);
    let bxt: crate::server::stack_preview::rc_astro::RcAstroProcessing =
        serde_json::from_value(serde_json::json!({"steps": [{"tool": "bxt"}]})).unwrap();
    let schemas = BTreeMap::from([(
        Red,
        crate::server::stack_preview::rc_astro::schemas_for(&Workers::default(), &bxt).unwrap(),
    )]);
    let mut processing = extracted(1.0);
    processing.input_deconvolutions.insert(Red, deconvolution);
    processing.input_rc_astro.insert(Red, bxt.clone());
    let tools = channel_tools("db", &processing, &sources, &schemas).unwrap();
    let chain = tools.rc_astro_chains[&Red].clone();
    let deconvolution_id = tools.deconvolution_ids[&Red].clone();
    let prepared = || {
        let mut public = running_color_job(&"a".repeat(64), StackJobState::Queued);
        public.sources = sources.clone();
        public.processing = Some(processing.clone());
        public.linear_input_id = Some("unprepared".into());
        public.input_deconvolution_ids = tools.deconvolution_ids.clone();
        PreparedColorJob {
            comet_join: None,
            stars_plan: None,
            public,
            stack_root: root.to_path_buf(),
            background_regions: BTreeMap::new(),
            rc_astro_schemas: schemas.clone(),
            rc_astro_chains: tools.rc_astro_chains.clone(),
            color_rc_astro: ColorRcAstroPlan::default(),
            color_calibration: None,
        }
    };
    assert!(!prepared().runs_quickly());

    // A card mid-write: the processed FITS is there, the manifest that
    // `persist_prefix` writes last is not. Composing would run the tool,
    // so it is not quick.
    let processed =
        crate::server::stack_preview::rc_astro::rc_astro_fits_path(root, chain.last().unwrap());
    std::fs::create_dir_all(processed.parent().unwrap()).unwrap();
    std::fs::write(&processed, b"partial").unwrap();
    assert!(!prepared().runs_quickly());
    std::fs::remove_file(&processed).unwrap();

    // The card deconvolves Red's stack and runs BlurXTerminator on it.
    let red_stack = psf_studio_core::image_io::open_linear_frame(
        crate::server::stack_preview::fits_path(root, &red, 0),
    )
    .unwrap();
    let (restored, result) =
        crate::server::stack_preview::stretch::apply_deconvolution(&red_stack.image, deconvolution)
            .unwrap();
    crate::server::stack_preview::stretch::store_deconvolution(
        root,
        &deconvolution_id,
        &restored,
        &red_stack.headers,
        &result,
    )
    .unwrap();
    crate::server::stack_preview::rc_astro::apply_rc_astro(
        RcAstroRunner {
            workers: &Workers::default(),
            person: true,
        },
        psf_studio_core::tools::chain::ChainSteps {
            stack_root: root,
            chain_ids: &chain,
            config: &bxt,
            schemas: &schemas[&Red],
        },
        &restored,
        &red_stack.headers,
        &mut |_, _| {},
        None,
        &mut || Ok(()),
    )
    .unwrap();
    assert_eq!(tool.invocations(), 1);
    assert!(prepared().runs_quickly());

    // The janitor pruned the deconvolution. The chain's result already
    // includes it, so composing stays quick and deconvolves nothing.
    std::fs::remove_dir_all(
        psf_stacking::hosted::stack_folder(root, psf_stacking::hosted::stack_kind::DECONVOLUTION)
            .join(&deconvolution_id),
    )
    .unwrap();
    assert!(prepared().runs_quickly());
    let built = compose_rgb(
        &state,
        root,
        &sources,
        processing.clone(),
        (&"b".repeat(64), &"e".repeat(64)),
        &schemas,
    );
    assert_eq!(
        phase_label(&built, StackColorProgressPhase::DeconvolvingInputs),
        "Reusing R RC-Astro result, deconvolution included"
    );
    assert!(
        !crate::server::stack_preview::stretch::deconvolution_cached(
            root,
            &deconvolution_id,
            deconvolution
        )
    );
    assert!(built.resolved_input_rc_astro.contains_key(&Red));
    assert_eq!(tool.invocations(), 1);
}
