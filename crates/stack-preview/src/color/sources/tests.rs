//! Tests of the channel stacks a target offers and whether a composition is current.

use super::*;
use crate::color::identity::source_family_key;
use crate::color::prepare::{required_roles, select_sources, validate_request};
use crate::color::tests::*;
use crate::color::*;
use crate::LatestStackPreviewGroup;

/// A database with one project and target 7, and the project's cards:
/// `groups` written as its latest index.
fn project_with_cards(
    temp: &FsPath,
    groups: Vec<LatestStackPreviewGroup>,
) -> crate::test_host::TestCatalog {
    let database_path = temp.join("scheduler.sqlite");
    if !database_path.exists() {
        let connection = psf_stacking::ts_schema::create_fresh_db(&database_path).unwrap();
        connection
            .execute_batch(
                "INSERT INTO project (Id, profileId, name) VALUES (1, 'default', 'Project');
                     INSERT INTO target (Id, name, active, epochcode, projectId)
                        VALUES (7, 'Color target', 1, 0, 1);",
            )
            .unwrap();
    }
    let ctx = crate::test_host::TestCatalog::new(
        "test".into(),
        "Test".into(),
        database_path.to_string_lossy().into_owned(),
        vec![temp.to_string_lossy().into_owned()],
        temp.join("cache").to_string_lossy().into_owned(),
    )
    .unwrap();
    let latest = LatestStackPreviews {
        schema_version: 2,
        database_id: "test".into(),
        project_id: psf_stacking::ids::ProjectId(1),
        updated_unix_seconds: 1,
        groups,
    };
    crate::stretch::write_json_atomic(
        &crate::latest_path(&ctx.stack_root, psf_stacking::ids::ProjectId(1)),
        &latest,
    )
    .unwrap();
    ctx
}

/// A card for a one-shot-color stack through `filter_name`, with a
/// three-plane FITS in the store: a slope of H-alpha across it and of
/// OIII down it, as an IMX571 records them, with noise.
fn color_stack_card(
    stack_root: &FsPath,
    filter_name: &str,
    index: usize,
) -> LatestStackPreviewGroup {
    use seiza_compose::LineResponse;
    let mut card = source_group(filter_name, index);
    card.group.output_channels = 3;
    card.group.sky_orientation = Some(stack_orientation(
        64,
        48,
        seiza_stacking::AffineTransform::IDENTITY,
    ));
    let (ha, oiii) = (LineResponse::IMX571_HA, LineResponse::IMX571_OIII);
    let mut state = 0x2545_f491_u32 + index as u32;
    let mut noise = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        f64::from(state % 1000) / 100.0
    };
    let mut data = Vec::new();
    for at in 0..64 * 48 {
        let (h, o) = (30.0 * (at % 64) as f64, 20.0 * (at / 64) as f64);
        data.push((500.0 + h * ha.red + o * oiii.red + noise()) as f32);
        data.push((700.0 + h * ha.green + o * oiii.green + noise()) as f32);
        data.push((400.0 + h * ha.blue + o * oiii.blue + noise()) as f32);
    }
    let image = seiza_stacking::LinearImage::new(64, 48, 3, data).unwrap();
    let path = crate::fits_path(stack_root, &card.job_id, card.group.index);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    seiza_stacking::write_linear_image_fits_f32(&path, &image, &[], &[]).unwrap();
    card
}

/// A one-shot-color stack's channels are channel sources: a dual-band
/// filter's stack gives H-alpha and OIII, so the target can build a
/// two-band palette; another mode, or a rebuilt stack, replaces them.
#[test]
fn a_one_shot_color_stack_is_split_into_channel_sources_of_its_mode() {
    use crate::osc_bands;
    use psf_studio_core::osc::{OscMode, OscSplit};
    let temp = tempfile::tempdir().unwrap();
    // The cards are written twice: the store's folder comes from the
    // context, and the stack's file goes in the store.
    let ctx = project_with_cards(temp.path(), Vec::new());
    let stack = color_stack_card(&ctx.stack_root, "L-eXtreme", 3);
    // A mono channel of the same target, beside it.
    let mono = source_group("SII", 4);
    let mono_path = crate::fits_path(&ctx.stack_root, &mono.job_id, mono.group.index);
    std::fs::create_dir_all(mono_path.parent().unwrap()).unwrap();
    std::fs::write(mono_path, b"fixture").unwrap();
    let cards = vec![stack.clone(), mono];
    let ctx = project_with_cards(temp.path(), cards.clone());
    // The project's cards with the channels split from them, as the
    // color catalog reads them.
    let catalog = |ctx: &crate::test_host::TestCatalog, cards: &[LatestStackPreviewGroup]| {
        let mut groups = cards.to_vec();
        groups.extend(osc_bands::current_groups(
            ctx,
            psf_stacking::ids::ProjectId(1),
            cards,
        ));
        LatestStackPreviews {
            schema_version: 2,
            database_id: "test".into(),
            project_id: psf_stacking::ids::ProjectId(1),
            updated_unix_seconds: 1,
            groups,
        }
    };

    // Before the split, the color stack offers nothing to color.
    let before = availability(&collect_sources(&ctx.stack_root, &catalog(&ctx, &cards)));
    assert!(before[0].narrowband_palettes.is_empty());

    let published = osc_bands::publish(&ctx, psf_stacking::ids::ProjectId(1));
    assert_eq!(
        (
            published.written,
            published.channels,
            published.failed.len()
        ),
        (2, 2, 0),
        "{published:?}"
    );
    let latest = catalog(&ctx, &cards);
    let sources = collect_sources(&ctx.stack_root, &latest);
    let target = &sources[&psf_stacking::ids::StackTarget(7)];
    let label = |role| target.by_role[&role][0].label.clone();
    assert_eq!(label(StackColorRole::Ha), "Ha (from L-eXtreme)");
    assert_eq!(label(StackColorRole::Oiii), "OIII (from L-eXtreme)");
    let ha = &target.by_role[&StackColorRole::Ha][0];
    // A channel is a stack of its own, on its parent's grid and frame.
    assert_ne!(ha.job_id, stack.job_id);
    assert_eq!(ha.group_index, 0);
    assert_eq!(ha.reference_image_id, stack.group.reference_image_id);
    assert_eq!(ha.sky_orientation, stack.group.sky_orientation);
    let frame = psf_studio_core::image_io::open_linear_frame(crate::fits_path(
        &ctx.stack_root,
        &ha.job_id,
        0,
    ))
    .unwrap();
    assert_eq!(
        (frame.image.width, frame.image.height, frame.image.channels),
        (64, 48, 1)
    );
    // H-alpha rises across the stack by its slope, 30 a pixel.
    let across = f64::from(frame.image.data[10 * 64 + 60] - frame.image.data[10 * 64 + 4]);
    assert!((across - 30.0 * 56.0).abs() < 30.0, "{across}");
    assert!(crate::preview_path(&ctx.stack_root, &ha.job_id, 0).is_file());
    assert!(crate::manifest_path(&ctx.stack_root, &ha.job_id).is_file());
    let offered = availability(&sources);
    assert!(offered[0]
        .narrowband_palettes
        .contains(&StackNarrowbandPalette::Hoo));
    // With the mono SII stack, the three-filter palettes too.
    assert!(offered[0]
        .narrowband_palettes
        .contains(&StackNarrowbandPalette::Sho));
    assert!(!offered[0].rgb_available);
    let view = osc_bands::view(&ctx, psf_stacking::ids::ProjectId(1), &cards);
    assert_eq!(view.filters.len(), 1);
    assert_eq!(
        (view.filters[0].mode, view.filters[0].suggested_mode),
        (OscMode::HaOiii, OscMode::HaOiii)
    );
    assert_eq!(view.channels.len(), 2);

    // Nothing changed: nothing is written again.
    let again = osc_bands::publish(&ctx, psf_stacking::ids::ProjectId(1));
    assert_eq!((again.written, again.channels), (0, 2));

    // Another mode: the old channels stop being sources at once, and
    // the split replaces them.
    osc_bands::save_mode(
        &ctx,
        psf_stacking::ids::ProjectId(1),
        "L-eXtreme",
        OscSplit::of(OscMode::Rgb),
    )
    .unwrap();
    assert!(osc_bands::current_groups(&ctx, psf_stacking::ids::ProjectId(1), &cards).is_empty());
    let rgb = osc_bands::publish(&ctx, psf_stacking::ids::ProjectId(1));
    assert_eq!((rgb.written, rgb.channels), (3, 3), "{rgb:?}");
    let sources = collect_sources(&ctx.stack_root, &catalog(&ctx, &cards));
    let offered = availability(&sources);
    assert!(offered[0].rgb_available);
    assert!(offered[0].narrowband_palettes.is_empty());
    assert_eq!(
        sources[&psf_stacking::ids::StackTarget(7)].by_role[&StackColorRole::Green][0].label,
        "G (from L-eXtreme)"
    );
    // The mode its name suggests is stored as no choice.
    osc_bands::save_mode(
        &ctx,
        psf_stacking::ids::ProjectId(1),
        "L-eXtreme",
        OscSplit::of(OscMode::HaOiii),
    )
    .unwrap();
    assert!(osc_bands::load_modes(&ctx, psf_stacking::ids::ProjectId(1))
        .filters
        .is_empty());
    let back = osc_bands::publish(&ctx, psf_stacking::ids::ProjectId(1));
    // The H-alpha and OIII files are in the store from before.
    assert_eq!((back.written, back.channels), (0, 2), "{back:?}");

    // A rebuilt stack: its channels are of the old build until split.
    let mut rebuilt = stack.clone();
    rebuilt.artifact_revision = "rev-rebuilt".into();
    let ctx = project_with_cards(temp.path(), vec![rebuilt.clone()]);
    assert!(osc_bands::current_groups(
        &ctx,
        psf_stacking::ids::ProjectId(1),
        std::slice::from_ref(&rebuilt)
    )
    .is_empty());
    let after = osc_bands::publish(&ctx, psf_stacking::ids::ProjectId(1));
    assert_eq!((after.written, after.channels), (2, 2), "{after:?}");
    let current = osc_bands::current_groups(
        &ctx,
        psf_stacking::ids::ProjectId(1),
        std::slice::from_ref(&rebuilt),
    );
    assert_eq!(current.len(), 2);
    assert_ne!(current[0].job_id, ha.job_id);
    // Bad responses are refused before anything is stored.
    let short = OscSplit {
        mode: OscMode::HaOiii,
        responses: Some(vec![seiza_compose::LineResponse::IMX571_HA]),
    };
    assert!(
        osc_bands::save_mode(&ctx, psf_stacking::ids::ProjectId(1), "L-eXtreme", short).is_err()
    );
}

#[test]
fn a_build_with_tools_from_before_the_move_is_out_of_date_and_one_without_is_not() {
    // An earlier release wrote neither field.
    let mut saved = running_color_job(&"a".repeat(64), StackJobState::Completed);
    let value = serde_json::to_value(&saved).unwrap();
    assert!(value.get("channel_tools_version").is_none(), "{value}");
    assert!(value.get("input_deconvolution_ids").is_none(), "{value}");
    assert_eq!(outdated_channel_tools(&saved), None, "no tools");

    let mut processing = StackColorProcessing::default();
    processing.input_deconvolutions.insert(
        StackColorRole::Red,
        seiza_deconvolution::DeconvolutionConfig::conservative(2.0),
    );
    saved.processing = Some(processing);
    assert_eq!(
        outdated_channel_tools(&saved),
        Some("deconvolution and RC-Astro now run on each channel's own stack"),
        "tools after registration"
    );
    saved.channel_tools_version = COLOR_CHANNEL_TOOLS_VERSION;
    assert_eq!(
        outdated_channel_tools(&saved),
        None,
        "tools on the channel stacks"
    );
}

#[test]
fn a_build_with_rc_astro_from_before_the_row_order_fix_is_out_of_date() {
    let mut saved = running_color_job(&"a".repeat(64), StackJobState::Completed);
    let mut processing = StackColorProcessing::default();
    processing.input_deconvolutions.insert(
        StackColorRole::Red,
        seiza_deconvolution::DeconvolutionConfig::conservative(2.0),
    );
    saved.processing = Some(processing);
    saved.channel_tools_version = 1;
    // Deconvolution never went through rc-astro, so its rows were right.
    assert_eq!(outdated_channel_tools(&saved), None);
    saved.processing.as_mut().unwrap().input_rc_astro.insert(
        StackColorRole::Green,
        serde_json::from_value(serde_json::json!({"steps": [{"tool": "bxt"}]})).unwrap(),
    );
    assert_eq!(
        outdated_channel_tools(&saved),
        Some("RC-Astro could return a channel upside down")
    );
    saved.channel_tools_version = COLOR_CHANNEL_TOOLS_VERSION;
    assert_eq!(outdated_channel_tools(&saved), None);
}

#[test]
fn duplicate_role_is_ambiguous_instead_of_picking_silently() {
    let cache = tempfile::tempdir().unwrap();
    let groups = vec![source_group("Ha", 0), source_group("H-alpha", 1)];
    for group in &groups {
        let path = crate::fits_path(cache.path(), &group.job_id, group.group.index);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"fixture").unwrap();
    }
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "db".into(),
        project_id: psf_stacking::ids::ProjectId(1),
        updated_unix_seconds: 1,
        groups,
    };
    let available = availability(&collect_sources(cache.path(), &latest));
    assert_eq!(available.len(), 1);
    assert_eq!(available[0].ambiguous_roles, [StackColorRole::Ha]);
    assert!(available[0].narrowband_palettes.is_empty());
}

/// PSF Studio opens a comet target's comet stacks as their own set, so
/// the catalog lists them apart from the star stacks: a comet stack
/// never makes its channel ambiguous. A comet stack that has not
/// recorded where the comet lies is left out.
#[test]
fn comet_stacks_are_listed_apart_from_the_star_stacks() {
    let cache = tempfile::tempdir().unwrap();
    let comet = |filter: &str, index: usize, stacked: bool| {
        let mut group = source_group(filter, index);
        group.group.comet = Some(crate::StackGroupComet {
            name: "C/2025 A6 (Lemmon)".into(),
            reference_nucleus: Some((50.0, 40.0)),
            pixels_per_hour: Some((3.0, -1.0)),
            from_site: true,
            median_nucleus_offset: None,
            measured_frames: 0,
            stacked: stacked.then_some(psf_stacking::comet::StackedComet {
                nucleus: (50.0, 40.0),
                path: [(48.0, 41.0), (52.0, 39.0)],
                motion: None,
            }),
        });
        group
    };
    let groups = vec![
        source_group("R", 0),
        source_group("G", 1),
        source_group("B", 2),
        comet("R", 3, true),
        comet("G", 4, true),
        comet("B", 5, false),
    ];
    for group in &groups {
        let path = crate::fits_path(cache.path(), &group.job_id, group.group.index);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"fixture").unwrap();
    }
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "db".into(),
        project_id: psf_stacking::ids::ProjectId(1),
        updated_unix_seconds: 1,
        groups,
    };
    let available = availability(&collect_sources(cache.path(), &latest));
    assert_eq!(available.len(), 1);
    let target = &available[0];
    assert!(target.ambiguous_roles.is_empty());
    assert!(target.rgb_available);
    let mut stars = target
        .source_candidates
        .iter()
        .map(|source| source.group_index)
        .collect::<Vec<_>>();
    stars.sort();
    assert_eq!(stars, [0, 1, 2]);
    assert_eq!(target.comet.as_deref(), Some("C/2025 A6 (Lemmon)"));
    assert_eq!(
        target
            .comet_candidates
            .iter()
            .map(|comet| comet.source.group_index)
            .collect::<Vec<_>>(),
        [3, 4]
    );
}

#[test]
fn mosaic_channels_offer_rgb_lrgb_and_every_supported_narrowband_palette() {
    let cache = tempfile::tempdir().unwrap();
    let groups = ["L", "R", "G", "B", "HA", "OIII", "SII"]
        .into_iter()
        .enumerate()
        .map(|(index, filter)| {
            let mut source = source_group(filter, index);
            source.group.target_id = psf_stacking::ids::StackTarget(-21);
            source.group.target_name = "Heart and Soul mosaic".into();
            source.group.reference_image_id = None;
            let path = crate::fits_path(cache.path(), &source.job_id, source.group.index);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"fixture").unwrap();
            source
        })
        .collect();
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "db".into(),
        project_id: psf_stacking::ids::ProjectId(21),
        updated_unix_seconds: 1,
        groups,
    };
    let targets = collect_sources(cache.path(), &latest);
    let available = availability(&targets);
    assert_eq!(available.len(), 1);
    assert_eq!(available[0].target_id, psf_stacking::ids::StackTarget(-21));
    assert!(available[0].rgb_available && available[0].lrgb_available);
    assert_eq!(
        available[0].narrowband_palettes,
        StackNarrowbandPalette::all(true)
    );
}

#[test]
fn rgb_is_available_without_a_luminance_stack() {
    let cache = tempfile::tempdir().unwrap();
    let groups = vec![
        source_group("R", 0),
        source_group("G", 1),
        source_group("B", 2),
    ];
    for group in &groups {
        let path = crate::fits_path(cache.path(), &group.job_id, group.group.index);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"fixture").unwrap();
    }
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "db".into(),
        project_id: psf_stacking::ids::ProjectId(1),
        updated_unix_seconds: 1,
        groups,
    };

    let available = availability(&collect_sources(cache.path(), &latest));

    assert_eq!(available.len(), 1);
    assert!(available[0].rgb_available);
    assert!(!available[0].lrgb_available);
    assert_eq!(
        required_roles(StackColorKind::Rgb, None),
        [
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue
        ]
    );
}

#[test]
fn wbpp_masters_of_one_filter_are_told_apart_by_their_sub_exposure() {
    let cache = tempfile::tempdir().unwrap();
    let mut groups = vec![
        source_group("R", 0),
        source_group("R", 1),
        source_group("G", 2),
    ];
    for (group, seconds) in groups.iter_mut().zip([Some(60.0), Some(300.0), None]) {
        group.wbpp = Some(crate::wbpp_stacks::WbppStackSource {
            master_file: "masterLight.xisf".into(),
            output_dir: "/wbpp".into(),
            exposure_seconds: seconds,
            drizzle: false,
            autocrop: true,
            imported_unix_seconds: 1,
            frames: None,
            log_name: None,
        });
        let path = crate::fits_path(cache.path(), &group.job_id, group.group.index);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"fixture").unwrap();
    }
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "db".into(),
        project_id: psf_stacking::ids::ProjectId(1),
        updated_unix_seconds: 1,
        groups,
    };
    let targets = collect_sources(cache.path(), &latest);
    let target = targets.get(&psf_stacking::ids::StackTarget(7)).unwrap();
    let mut reds = target.by_role[&StackColorRole::Red]
        .iter()
        .map(|source| source.label.as_str())
        .collect::<Vec<_>>();
    reds.sort();
    assert_eq!(reds, ["R (WBPP, 300 s)", "R (WBPP, 60 s)"]);
    assert_eq!(target.by_role[&StackColorRole::Green][0].label, "G (WBPP)");
}

#[test]
fn exposure_candidates_require_an_explicit_current_source() {
    let cache = tempfile::tempdir().unwrap();
    let mut groups = vec![
        source_group("R", 0),
        source_group("R", 1),
        source_group("G", 2),
        source_group("B", 3),
    ];
    for (index, group) in groups.iter_mut().enumerate() {
        let seconds = if index == 1 { 300.0 } else { 30.0 };
        group.group.exposure_group = Some(psf_guard_core::exposure_groups::ExposureGroup {
            key: format!("{seconds}"),
            label: format!("{seconds} s"),
            min_seconds: Some(seconds),
            max_seconds: Some(seconds),
        });
        let path = crate::fits_path(cache.path(), &group.job_id, group.group.index);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"fixture").unwrap();
    }
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "db".into(),
        project_id: psf_stacking::ids::ProjectId(1),
        updated_unix_seconds: 1,
        groups,
    };
    let targets = collect_sources(cache.path(), &latest);
    let target = targets.get(&psf_stacking::ids::StackTarget(7)).unwrap();
    let catalog = availability(&targets);
    assert!(catalog[0].rgb_available);
    assert_eq!(catalog[0].source_candidates.len(), 4);
    assert_eq!(catalog[0].ambiguous_roles, [StackColorRole::Red]);
    assert_eq!(catalog[0].source_candidates[0].label, "R (30 s)");
    let mut request: StackColorRequest = serde_json::from_value(serde_json::json!({
        "target_id": 7, "kind": "rgb"
    }))
    .unwrap();
    assert!(select_sources(target, &request).is_err());
    let selected = &target.by_role[&StackColorRole::Red][0];
    request.input_sources.insert(
        StackColorRole::Red,
        StackColorSourceRef {
            job_id: selected.job_id.clone(),
            group_index: selected.group_index,
            artifact_revision: selected.artifact_revision.clone(),
        },
    );
    let sources = select_sources(target, &request).unwrap();
    assert_eq!(sources.len(), 3);
    assert_eq!(sources[0].job_id, selected.job_id);
    let mut queued = running_color_job(&"a".repeat(64), StackJobState::Queued);
    queued.database_id = latest.database_id.clone();
    queued.project_id = latest.project_id;
    queued.target_id = request.target_id;
    queued.sources = sources.clone();
    assert!(validate_current_color_sources(&queued, &latest).is_ok());
    let mut rebuilt = latest.clone();
    rebuilt.groups[0].artifact_revision = "rebuilt-while-queued".into();
    assert!(validate_current_color_sources(&queued, &rebuilt).is_err());
    let mut regrouped = latest.clone();
    regrouped.groups.clear();
    assert!(validate_current_color_sources(&queued, &regrouped).is_err());
    let mut other_target = latest.clone();
    other_target.groups[0].group.target_id.0 += 1;
    assert!(validate_current_color_sources(&queued, &other_target).is_err());
    let mut other_project = latest.clone();
    other_project.project_id.0 += 1;
    assert!(validate_current_color_sources(&queued, &other_project).is_err());
    let mut stale = request.clone();
    stale
        .input_sources
        .get_mut(&StackColorRole::Red)
        .unwrap()
        .artifact_revision = "old".into();
    assert!(select_sources(target, &stale).is_err());
    let mut wrong_role = request.clone();
    let green = &target.by_role[&StackColorRole::Green][0];
    wrong_role.input_sources.insert(
        StackColorRole::Red,
        StackColorSourceRef {
            job_id: green.job_id.clone(),
            group_index: green.group_index,
            artifact_revision: green.artifact_revision.clone(),
        },
    );
    assert!(select_sources(target, &wrong_role).is_err());
    let mut foreign_target = request.clone();
    foreign_target
        .input_sources
        .get_mut(&StackColorRole::Red)
        .unwrap()
        .job_id = "f".repeat(64);
    assert!(select_sources(target, &foreign_target).is_err());
    request.input_sources.insert(
        StackColorRole::Ha,
        StackColorSourceRef {
            job_id: selected.job_id.clone(),
            group_index: selected.group_index,
            artifact_revision: selected.artifact_revision.clone(),
        },
    );
    assert!(validate_request(&request).is_err());

    let mut variant = sources.clone();
    variant[0] = target.by_role[&StackColorRole::Red][1].clone();
    assert_ne!(source_family_key(&sources), source_family_key(&variant));
    let original_key = source_family_key(&variant);
    variant.reverse();
    for source in &mut variant {
        source.job_id = "new".into();
        source.artifact_revision = "new".into();
        source.group_index += 3;
    }
    assert_eq!(original_key, source_family_key(&variant));
}

#[test]
fn single_sources_remain_automatic_and_non_mono_artifacts_are_excluded() {
    let cache = tempfile::tempdir().unwrap();
    let mut groups = vec![
        source_group("R", 0),
        source_group("G", 1),
        source_group("B", 2),
        source_group("R", 3),
    ];
    groups[3].group.output_channels = 3;
    for group in &groups {
        let path = crate::fits_path(cache.path(), &group.job_id, group.group.index);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"fixture").unwrap();
    }
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "db".into(),
        project_id: psf_stacking::ids::ProjectId(1),
        updated_unix_seconds: 1,
        groups,
    };
    let targets = collect_sources(cache.path(), &latest);
    let request: StackColorRequest = serde_json::from_value(serde_json::json!({
        "target_id": 7, "kind": "rgb"
    }))
    .unwrap();
    let sources = select_sources(&targets[&psf_stacking::ids::StackTarget(7)], &request).unwrap();
    assert_eq!(sources.len(), 3);
    assert_eq!(source_family_key(&sources), "");

    // The same filters from WBPP are another family, so a WBPP composite
    // and PSF Guard's own never replace each other.
    let mut wbpp = sources.clone();
    for source in &mut wbpp {
        source.wbpp = true;
    }
    let wbpp_key = source_family_key(&wbpp);
    assert_ne!(wbpp_key, "");
    wbpp[0].wbpp = false;
    assert_ne!(source_family_key(&wbpp), wbpp_key);
}
