//! Helpers the color tests share, and tests of what the module itself holds.

use super::compose::{compose_color, ColorPlans};
use super::identity::{channel_tools, color_rc_astro_chain_ids};
use super::progress::color_progress;
use super::queue::ColorStop;
use super::*;
use crate::test_host::TestHost;
use crate::{
    LatestStackPreviewGroup, StackGroupState, StackGroupStatus, SEIZA_COMPOSE_OUTPUT_VERSION,
};
use psf_guard_workers::workers::Workers;
use psf_stacking::concurrency::Stop;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::{ImageId, ProjectId, StackTarget};
use psf_stacking::stacking::StackSkyOrientation;
use psf_studio_core::color::classify_filter;
use seiza_background::{BackgroundConfig, CorrectionMode};

pub(super) fn stack_orientation(
    output_width: usize,
    output_height: usize,
    source_to_output: seiza_stacking::AffineTransform,
) -> StackSkyOrientation {
    StackSkyOrientation {
        convention: seiza_stacking::SKY_ORIENTATION_NAME.into(),
        version: seiza_stacking::SKY_ORIENTATION_VERSION,
        source: "embedded_wcs".into(),
        output_width,
        output_height,
        source_to_output,
    }
}

pub(super) fn source_group(filter_name: &str, index: usize) -> LatestStackPreviewGroup {
    LatestStackPreviewGroup {
        default_setup: None,
        job_id: format!("{index:064x}"),
        artifact_revision: format!("rev-{index}"),
        accepted_only: false,
        order: psf_stacking::stacking::snr::StackFrameOrder::Capture,
        scoring: psf_stacking::stacking::StackScoringSettings::default(),
        method: Default::default(),
        wbpp: None,
        osc: None,
        created_unix_seconds: 10,
        cache_version: crate::STACK_PREVIEW_CACHE_VERSION,
        group: StackGroupStatus {
            comet: None,
            fusion: None,
            snr: None,
            snr_url: None,
            final_pass: None,
            calibration_progress: None,
            index,
            target_id: StackTarget(7),
            target_name: "Color target".into(),
            filter_name: filter_name.into(),
            exposure_group: None,
            state: StackGroupState::Ready,
            phase: "ready".into(),
            total_candidates: 3,
            eligible_frames: 3,
            quality_excluded: 0,
            missing_files: 0,
            calibration_excluded: 0,
            processed_frames: 3,
            accepted_frames: 3,
            rejected_frames: 0,
            reused_frames: 0,
            resume_note: None,
            output_channels: 1,
            sky_orientation: Some(stack_orientation(
                100,
                80,
                seiza_stacking::AffineTransform::IDENTITY,
            )),
            reference_image_id: Some(ImageId(1)),
            color_calibration: None,
            color_calibration_basis: None,
            color_calibration_outdated: None,
            preview_stretch_version: None,
            preview_revision: None,
            live_preview: None,
            preview_render_failed: None,
            total_exposure_seconds: 180.0,
            preview_url: None,
            fits_url: None,
            error: None,
            calibration: psf_stacking::calibration::AppliedCalibration::default(),
            input_images: Vec::new(),
            frames: Vec::new(),
        },
    }
}

/// A star field every channel shares, shifted by `(dx, dy)` pixels as
/// another channel's stack would be, written where a stack build leaves
/// its group's FITS. The first `uncovered` columns are `NaN`.
pub(super) fn star_stack(
    stack_root: &FsPath,
    job_id: &str,
    shift: (usize, usize),
    level: f32,
    uncovered: usize,
) {
    star_stack_with(stack_root, job_id, shift, level, uncovered, &[]);
}

/// [`star_stack`], on the canvas with id `canvas`, as a fused stack is.
pub(super) fn star_stack_on_canvas(
    stack_root: &FsPath,
    job_id: &str,
    shift: (usize, usize),
    canvas: &str,
) {
    let card = seiza_fits::WriteHeaderCard::new(
        psf_studio_core::shared_canvas::CANVAS_CARD,
        seiza_fits::HeaderValue::String(canvas.into()),
    );
    star_stack_with(stack_root, job_id, shift, 100.0, 0, &[card]);
}

fn star_stack_with(
    stack_root: &FsPath,
    job_id: &str,
    (dx, dy): (usize, usize),
    level: f32,
    uncovered: usize,
    cards: &[seiza_fits::WriteHeaderCard],
) {
    let (width, height) = (512usize, 384usize);
    // A little deterministic noise, so the background has a spread.
    let mut data = (0..width * height)
        .map(|index| level + ((index * 7_919) % 23) as f32 * 0.4)
        .collect::<Vec<_>>();
    for star in 0..120usize {
        let cx = 14 + dx + (star * 83 + 29) % (width - 40);
        let cy = 14 + dy + (star * 47 + 17) % (height - 40);
        let amplitude = 900.0 + ((star * 137) % 4_000) as f32;
        let sigma = 1.15 + (star % 4) as f32 * 0.16;
        for oy in -5i32..=5 {
            for ox in -5i32..=5 {
                let radius = (ox * ox + oy * oy) as f32;
                let x = (cx as i32 + ox) as usize;
                let y = (cy as i32 + oy) as usize;
                data[y * width + x] += amplitude * (-radius / (2.0 * sigma * sigma)).exp();
            }
        }
    }
    for row in data.chunks_mut(width) {
        row[..uncovered].fill(f32::NAN);
    }
    let path = crate::fits_path(stack_root, job_id, 0);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    write_processed_image_fits_f32(
        &path,
        &LinearImage::new(width, height, 1, data).unwrap(),
        &[],
        cards,
    )
    .unwrap();
}

/// Background extraction at `strength`, without catalog protection.
pub(super) fn extracted(strength: f64) -> StackColorProcessing {
    StackColorProcessing {
        background_extraction: Some(StackBackgroundExtraction {
            config: BackgroundConfig::default(),
            correction_mode: CorrectionMode::Subtract,
            strength,
            protect_catalog_emission: false,
        }),
        ..StackColorProcessing::default()
    }
}

/// Run an RGB build of `sources` with `processing` as the stack line
/// does, with the tool ids `prepare_color_job` would give it, and return
/// the finished job.
pub(super) fn compose_rgb(
    state: &Arc<TestHost>,
    root: &FsPath,
    sources: &[StackColorSource],
    processing: StackColorProcessing,
    (job_id, input_id): (&str, &str),
    rc_astro_schemas: &BTreeMap<StackColorRole, Vec<(String, seiza_stacking::ExternalToolSchema)>>,
) -> StackColorJob {
    let tools = channel_tools(
        &DatabaseId::from("db"),
        &processing,
        sources,
        rc_astro_schemas,
    )
    .unwrap();
    let mut job = running_color_job(job_id, StackJobState::Running);
    job.kind = StackColorKind::Rgb;
    job.combination = processing
        .emission
        .as_ref()
        .map(|_| emission::CombinedColorRecipe::Emission);
    job.palette = None;
    job.sources = sources.to_vec();
    job.progress = color_progress(sources.len(), Some(&processing));
    job.processing = Some(processing);
    job.linear_input_id = Some(input_id.into());
    job.input_deconvolution_ids = tools.deconvolution_ids;
    job.input_rc_astro_ids = tools
        .rc_astro_chains
        .iter()
        .map(|(role, chain)| (*role, chain.last().unwrap().clone()))
        .collect();
    job.channel_tools_version = COLOR_CHANNEL_TOOLS_VERSION;
    let color_rc_astro = job
        .processing
        .as_ref()
        .and_then(|processing| processing.color_rc_astro.as_ref())
        .map(|config| {
            let schemas = crate::rc_astro::schemas_for(&Workers::default(), config).unwrap();
            ColorRcAstroPlan {
                chain: color_rc_astro_chain_ids(
                    &DatabaseId::from("db"),
                    input_id,
                    RGB_ROLES,
                    config,
                    &schemas,
                )
                .unwrap(),
                schemas,
            }
        })
        .unwrap_or_default();
    job.color_rc_astro_id = color_rc_astro.chain.last().cloned();
    assert!(state.jobs.stack_previews.insert_color(job.clone()));
    let stop = ColorStop {
        cancel: Stop::new(),
    };
    compose_color(
        state,
        &job,
        root,
        ColorPlans {
            background_regions: &BTreeMap::new(),
            rc_astro_schemas,
            rc_astro_chains: &tools.rc_astro_chains,
            color_rc_astro: &color_rc_astro,
            color_calibration: None,
            stars_plan: None,
            comet_join: None,
        },
        &stop,
    )
    .unwrap();
    state.jobs.stack_previews.get_color(job_id).unwrap()
}

pub(super) fn phase_label(job: &StackColorJob, phase: StackColorProgressPhase) -> String {
    job.progress
        .phases
        .iter()
        .find(|entry| entry.phase == phase)
        .map(|entry| entry.label.clone())
        .unwrap()
}

pub(super) fn running_color_job(job_id: &str, state: StackJobState) -> StackColorJob {
    let mut progress = color_progress(3, None);
    progress.completed_units = 4;
    StackColorJob {
        comet: None,
        combination: None,
        automatic_palette: false,
        stars: None,
        narrowband_resolution: None,
        narrowband_balance: None,
        continuum: Vec::new(),
        automatic: false,
        schema_version: 1,
        job_id: job_id.into(),
        database_id: "db-test".into(),
        project_id: ProjectId(7),
        target_id: StackTarget(42),
        target_name: "Color target".into(),
        kind: StackColorKind::Narrowband,
        palette: Some(StackNarrowbandPalette::Sho),
        crop: StackColorCrop::None,
        crop_report: None,
        label: "SHO".into(),
        source_family_key: String::new(),
        state,
        phase: "Registering source channels".into(),
        processed_channels: 1,
        total_channels: 3,
        progress,
        created_unix_seconds: 200,
        artifact_revision: "rev".into(),
        cache_version: STACK_COLOR_CACHE_VERSION,
        stacking_version: SEIZA_STACKING_OUTPUT_VERSION.into(),
        compose_version: SEIZA_COMPOSE_OUTPUT_VERSION.into(),
        background_version: SEIZA_BACKGROUND_VERSION.into(),
        deconvolution_version: String::new(),
        linear_input_id: None,
        sources: Vec::new(),
        processing: None,
        resolved_input_stretches: BTreeMap::new(),
        resolved_input_deconvolutions: BTreeMap::new(),
        resolved_input_rc_astro: BTreeMap::new(),
        input_rc_astro_ids: BTreeMap::new(),
        input_deconvolution_ids: BTreeMap::new(),
        channel_tools_version: 0,
        followed_channel_processing: BTreeMap::new(),
        color_rc_astro_id: None,
        resolved_color_rc_astro: None,
        resolved_output_stretches: Vec::new(),
        resolved_backgrounds: BTreeMap::new(),
        resolved_background_protection: BTreeMap::new(),
        background_protection_fallbacks: BTreeMap::new(),
        preview_url: String::new(),
        fits_url: String::new(),
        error: None,
        outdated: false,
        outdated_reason: None,
        preparing: None,
        replaced_by: Vec::new(),
        color_calibration_basis: None,
        color_calibration: None,
    }
}

pub(super) fn channel(
    role: StackColorRole,
    filter: &str,
    job: &str,
    wbpp: bool,
) -> StackColorSource {
    StackColorSource {
        role,
        filter_name: filter.into(),
        label: filter.into(),
        exposure_group: None,
        job_id: job.into(),
        group_index: 0,
        artifact_revision: format!("rev-{job}"),
        accepted_frames: 5,
        wbpp,
        total_exposure_seconds: None,
        reference_image_id: None,
        sky_orientation: None,
        registration_transform: None,
    }
}

pub(super) fn sources(channels: Vec<StackColorSource>) -> TargetSources {
    let mut by_role = BTreeMap::<StackColorRole, Vec<StackColorSource>>::new();
    for source in channels {
        by_role.entry(source.role).or_default().push(source);
    }
    TargetSources {
        comets: Vec::new(),
        target_name: "Color target".into(),
        by_role,
        unmapped_filters: Vec::new(),
    }
}

pub(super) fn defaults() -> StackColorProcessing {
    StackColorProcessing {
        input_stretches: [
            StackColorRole::Luminance,
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
            StackColorRole::Ha,
        ]
        .into_iter()
        .map(|role| (role, Vec::new()))
        .collect(),
        ..Default::default()
    }
}

pub(super) fn deconvolution(fwhm: f32) -> seiza_deconvolution::DeconvolutionConfig {
    seiza_deconvolution::DeconvolutionConfig::conservative(fwhm)
}

#[test]
fn processing_saved_before_the_choice_keeps_its_own_settings() {
    // A record from an earlier release has no `input_processing`.
    let saved: StackColorProcessing = serde_json::from_value(serde_json::json!({
        "background_extraction": null,
        "input_deconvolutions": {"red": deconvolution(2.5)},
        "input_stretches": {},
        "output_stretches": [],
    }))
    .unwrap();
    assert_eq!(saved.input_processing, ColorInputProcessing::Own);
    assert!(saved
        .input_deconvolutions
        .contains_key(&StackColorRole::Red));
    // Written back, it is the record it was: its job id is unchanged.
    let written = serde_json::to_value(&saved).unwrap();
    assert!(written.get("input_processing").is_none(), "{written}");

    let following = StackColorProcessing {
        input_processing: ColorInputProcessing::Channels,
        ..saved
    };
    assert_eq!(
        serde_json::to_value(&following).unwrap()["input_processing"],
        "channels"
    );
}

#[test]
fn recognizes_common_scheduler_filter_names_conservatively() {
    assert_eq!(
        classify_filter("Luminance"),
        Some(StackColorRole::Luminance)
    );
    assert_eq!(
        classify_filter("Chroma Red 36mm"),
        Some(StackColorRole::Red)
    );
    assert_eq!(
        classify_filter("Antlia 3nm H-alpha"),
        Some(StackColorRole::Ha)
    );
    assert_eq!(
        classify_filter("H-alpha 3nm mounted"),
        Some(StackColorRole::Ha)
    );
    assert_eq!(
        classify_filter("Chroma Oxygen III 3nm"),
        Some(StackColorRole::Oiii)
    );
    assert_eq!(classify_filter("OIII"), Some(StackColorRole::Oiii));
    assert_eq!(classify_filter("S2"), Some(StackColorRole::Sii));
    assert_eq!(classify_filter("L-eXtreme"), None);
    assert_eq!(classify_filter("Red Green test"), None);
}

#[test]
fn palette_requirements_match_two_and_three_filter_sets() {
    assert_eq!(
        StackNarrowbandPalette::all(false),
        vec![
            StackNarrowbandPalette::Hoo,
            StackNarrowbandPalette::ForaxxHoo
        ]
    );
    let three = StackNarrowbandPalette::all(true);
    assert!(three.contains(&StackNarrowbandPalette::Sho));
    assert!(three.contains(&StackNarrowbandPalette::ForaxxSho));
    assert!(three.contains(&StackNarrowbandPalette::Hoo));
}

#[test]
fn a_request_without_a_crop_keeps_the_whole_grid() {
    let request: StackColorRequest =
        serde_json::from_str(r#"{"target_id":1,"kind":"rgb"}"#).expect("older clients omit it");
    assert_eq!(request.crop, StackColorCrop::None);
    let inscribed: StackColorRequest =
        serde_json::from_str(r#"{"target_id":1,"kind":"rgb","crop":"inscribed"}"#).unwrap();
    assert_eq!(inscribed.crop, StackColorCrop::Inscribed);
    assert_eq!(
        serde_json::to_value(StackColorCrop::Bounds).unwrap(),
        serde_json::json!("bounds")
    );
}

#[test]
fn a_crop_report_names_channels_by_composition_order() {
    let covered = |blank_rows: usize| {
        let values = (0..64 * 64)
            .map(|index| {
                if index / 64 < blank_rows {
                    f32::NAN
                } else {
                    0.25
                }
            })
            .collect::<Vec<_>>();
        LinearImage::new(64, 64, 1, values).unwrap()
    };
    let composition = combine_rgb(
        &covered(0),
        &covered(2),
        &covered(6),
        &ColorOptions {
            normalization: ColorNormalization::None,
            crop: ColorCrop::Inscribed,
            ..ColorOptions::default()
        },
    )
    .unwrap();
    let report = StackColorCropReport::from_seiza(
        composition.crop.as_ref().expect("a cropped composition"),
        &[
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ],
    );
    assert_eq!((report.grid_width, report.grid_height), (64, 64));
    assert_eq!((report.x, report.y), (0, 6));
    assert_eq!((report.width, report.height), (64, 58));
    assert!((report.retained_fraction - 58.0 / 64.0).abs() < 1.0e-9);
    assert_eq!(
        report
            .channels
            .iter()
            .map(|channel| channel.role)
            .collect::<Vec<_>>(),
        vec![
            Some(StackColorRole::Red),
            Some(StackColorRole::Green),
            Some(StackColorRole::Blue),
        ]
    );
    assert!(report.channels.iter().all(|channel| !channel.off_center));
}

#[test]
fn older_background_requests_keep_catalog_protection_enabled() {
    let extraction: StackBackgroundExtraction = serde_json::from_value(serde_json::json!({
        "config": BackgroundConfig::default(),
        "correction_mode": "subtract",
        "strength": 1.0
    }))
    .unwrap();

    assert!(extraction.protect_catalog_emission);
}

pub(super) fn calibration_basis(size_bytes: u64) -> StackColorCalibrationBasis {
    StackColorCalibrationBasis {
        mosaic_canvas: false,
        mosaic_retry_fingerprint: None,
        reference_image_id: Some(ImageId(41)),
        solution_fingerprint: Some("solve".into()),
        compose_version: SEIZA_COMPOSE_OUTPUT_VERSION.into(),
        sensor: None,
        gaia_spectra: None,
        space: None,
        catalog: Some(
            psf_guard_quality::astrometry::AstrometryCatalogFileSignature {
                name: "gaia_photometry".into(),
                path: "/catalogs/stars-gaia-photometry.bin".into(),
                format: "SEIZAPH1".into(),
                size_bytes,
                modified_unix_seconds: 1,
                modified_subsec_nanos: 0,
                sha256: None,
                companions: None,
            },
        ),
        observation_epoch: None,
    }
}

#[test]
fn disabled_deconvolution_keeps_legacy_processing_serialization() {
    let processing = StackColorProcessing::default();
    let encoded = serde_json::to_value(processing).unwrap();

    assert!(encoded.get("input_deconvolutions").is_none());
}
