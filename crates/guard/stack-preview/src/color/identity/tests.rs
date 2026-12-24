//! Tests of the ids a composition and its inputs are cached under.

use super::*;
use crate::color::prepare::resolve_color_calibration;
use crate::color::tests::*;
use crate::color::*;
use crate::color_calibration;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::{ImageId, ProjectId, StackTarget};

fn rc_astro_schema(tool: &str) -> seiza_stacking::ExternalToolSchema {
    serde_json::from_value(serde_json::json!({
        "schema_version": 6,
        "cli_version": "2.6.6",
        "key": tool,
        "name": format!("RC-Astro {tool}"),
        "ml_version": 4,
        "licensed": true,
        "license_message": null,
        "parameters": [],
    }))
    .unwrap()
}

#[test]
fn a_channels_tools_key_on_its_own_stack_with_the_ids_its_card_uses() {
    use StackColorRole::{Ha, Oiii, Sii};
    let narrowband = |oiii: &str| {
        vec![
            channel(Ha, "Ha", "ha-1", false),
            channel(Oiii, "OIII", oiii, false),
            channel(Sii, "SII", "sii-1", false),
        ]
    };
    let deconvolution = seiza_deconvolution::DeconvolutionConfig::conservative(2.5);
    let bxt: crate::rc_astro::RcAstroProcessing =
        serde_json::from_value(serde_json::json!({"steps": [{"tool": "bxt"}]})).unwrap();
    let processing = |background: bool| {
        let mut processing: StackColorProcessing = serde_json::from_value(if background {
            serde_json::json!({
                "background_extraction": {"config": {}, "protect_catalog_emission": false},
                "input_stretches": {},
                "output_stretches": []
            })
        } else {
            serde_json::json!({"input_stretches": {}, "output_stretches": []})
        })
        .unwrap();
        processing.input_deconvolutions.insert(Sii, deconvolution);
        processing.input_deconvolutions.insert(Oiii, deconvolution);
        processing.input_rc_astro.insert(Sii, bxt.clone());
        processing
    };
    let schemas = BTreeMap::from([(Sii, vec![("bxt".to_string(), rc_astro_schema("bxt"))])]);
    let tools = |processing: &StackColorProcessing, sources: &[StackColorSource]| {
        channel_tools(&DatabaseId::from("db"), processing, sources, &schemas).unwrap()
    };
    let before = narrowband("oiii-1");
    let plain = tools(&processing(false), &before);

    // The ids are the card's: the channel's own stack and the settings.
    let sii = &before[2];
    let card_key = crate::stretch::mono_source_key(&sii.job_id, sii.group_index);
    let card_deconvolution = crate::stretch::deconvolution_cache_id(
        &DatabaseId::from("db"),
        &card_key,
        &sii.artifact_revision,
        &deconvolution,
    )
    .unwrap();
    assert_eq!(plain.deconvolution_ids[&Sii], card_deconvolution);
    assert_eq!(
        plain.rc_astro_chains[&Sii],
        crate::rc_astro::rc_astro_chain_ids(
            &DatabaseId::from("db"),
            &card_key,
            &sii.artifact_revision,
            &bxt,
            &schemas[&Sii],
            Some(&card_deconvolution),
        )
        .unwrap()
    );
    // A channel without tools has no entry.
    assert!(!plain.deconvolution_ids.contains_key(&Ha));
    assert!(!plain.rc_astro_chains.contains_key(&Oiii));

    // Background extraction fits after the tools, so it moves none of them.
    let extracted = tools(&processing(true), &before);
    assert_eq!(extracted.deconvolution_ids, plain.deconvolution_ids);
    assert_eq!(extracted.rc_astro_chains, plain.rc_astro_chains);

    // New OIII frames rerun OIII's tools alone, even with background
    // extraction fitting one model across the channels.
    let after = tools(&processing(true), &narrowband("oiii-2"));
    assert_eq!(after.deconvolution_ids[&Sii], plain.deconvolution_ids[&Sii]);
    assert_eq!(after.rc_astro_chains[&Sii], plain.rc_astro_chains[&Sii]);
    assert_ne!(
        after.deconvolution_ids[&Oiii],
        plain.deconvolution_ids[&Oiii]
    );

    // A new reference stack moves no other channel's tools either: they
    // run before registration.
    let mut new_reference = narrowband("oiii-1");
    new_reference[0] = channel(Ha, "Ha", "ha-2", false);
    let moved = tools(&processing(false), &new_reference);
    assert_eq!(moved.deconvolution_ids, plain.deconvolution_ids);
    assert_eq!(moved.rc_astro_chains, plain.rc_astro_chains);

    // A channel's processed stack is named by its chain's last step,
    // which already names the deconvolution before it.
    let processed = processed_channel_ids(&plain.deconvolution_ids, &plain.rc_astro_chains);
    assert_eq!(
        processed[&Sii],
        *plain.rc_astro_chains[&Sii].last().unwrap()
    );
    assert_eq!(processed[&Oiii], plain.deconvolution_ids[&Oiii]);
    assert!(!processed.contains_key(&Ha));
}

#[test]
fn prepared_inputs_key_on_the_processed_channels_only_when_there_are_tools() {
    use StackColorRole::{Blue, Green, Red};
    let sources = vec![
        channel(Red, "R", "red", false),
        channel(Green, "G", "green", false),
        channel(Blue, "B", "blue", false),
    ];
    let processing = StackColorProcessing::default();
    let protection = BTreeMap::new();
    let id = |processed: &BTreeMap<StackColorRole, String>| {
        color_input_cache_id(
            &DatabaseId::from("db"),
            ProjectId(2),
            StackTarget(3),
            &processing,
            &sources,
            &protection,
            processed,
        )
        .unwrap()
    };
    let none = id(&BTreeMap::new());
    let deconvolved = id(&BTreeMap::from([(Red, "decon-1".to_string())]));
    let retuned = id(&BTreeMap::from([(Red, "decon-2".to_string())]));
    assert_ne!(none, deconvolved);
    assert_ne!(deconvolved, retuned);
}

#[test]
fn a_color_build_with_its_own_steps_keeps_the_job_id_it_had_before_providers() {
    let request: StackColorRequest = serde_json::from_value(serde_json::json!({
        "target_id": 1, "kind": "rgb",
        "processing": {
            "input_rc_astro": {"red": {"steps": [
                {"tool": "bxt", "parameters": {"ss": 0.4}}, {"tool": "nxt", "parameters": {}}
            ]}},
            "color_rc_astro": {"steps": [{"tool": "nxt", "parameters": {}}]}
        }
    }))
    .unwrap();
    // The bytes the id hashes for the processing are the ones the
    // release before providers hashed: each step as {tool, parameters}.
    let hashed = String::from_utf8(
        psf_guard_workers::remote_work::steps::identity_json(&request.processing).unwrap(),
    )
    .unwrap();
    assert!(
        hashed.contains(
            r#""input_rc_astro":{"red":{"steps":[{"tool":"bxt","parameters":{"ss":0.4}},{"tool":"nxt","parameters":{}}]}}"#
        ),
        "{hashed}"
    );
    assert!(
        hashed.contains(r#""color_rc_astro":{"steps":[{"tool":"nxt","parameters":{}}]}"#),
        "{hashed}"
    );
    assert!(
        !hashed.contains("provider") && !hashed.contains("category"),
        "{hashed}"
    );
    // What a client and a stored record get still has both spellings.
    let written = serde_json::to_string(&request.processing).unwrap();
    assert!(written.contains(r#""provider":"bxt""#), "{written}");
    let id = color_job_id(&ColorJobIdentity {
        database_id: &DatabaseId::from("db"),
        project_id: ProjectId(1),
        request: &request,
        label: "RGB",
        channel_tools_input_id: None,
        color_rc_astro_id: None,
        background_protection: &BTreeMap::new(),
        color_calibration_basis: None,
        sources: &[],
    })
    .unwrap();
    // The id this build gives. With the bytes above unchanged it is the
    // id the earlier release gave; a change here recomposes every
    // color build that has steps of its own. It also hashes Seiza's
    // stacking and color composition output versions and the
    // seiza-background version, so it was recorded again for Seiza
    // 0.57 (seiza-stacking output 0.62.0, seiza-background 0.4.0) and
    // again when color composition moved to seiza-compose (output
    // 0.1.0), and when its star reduction began drawing stars smaller
    // (output 0.3.0), and when seiza-stacking began to read the Bayer
    // pattern N.I.N.A. writes in an XISF frame (output 0.67.0), and for
    // the Seiza 0.59 release (seiza-background 0.5.0), and when
    // registration kept Lanczos-3's full kernel where it clamps (output
    // 0.68.0, theatrus/seiza#540), and when a clipped core began to take
    // the color of the light around it (color composition output 0.5.0,
    // theatrus/seiza#546, and this cache's version 18), and when a
    // stack's reference began to come from the frames that hold the
    // group's stars (output 0.75.0, theatrus/seiza#566), and when a
    // monolithic stack began to find defects after each calibration it
    // assigns (output 0.76.0, theatrus/seiza#570), and when color
    // calibration began to read Gaia DR4 catalogs (color composition
    // output 0.13.0, theatrus/seiza#560), and when Seiza 0.70 and 0.71
    // numbered that output 0.14.0 and 0.15.0 for the Gaia DR4 default
    // catalogs and the calibration against DR4 spectra, and for the
    // Seiza 0.72.1 release (seiza-stacking output 0.81.0, where a
    // wide-field mosaic keeps its lens correction, and seiza-background
    // 0.5.1), and for the Seiza 0.72.3 release (seiza-stacking output
    // 0.82.0, where a saved mosaic reopens with the panel grouping it
    // was stacked with), and for the Seiza 0.72.6 release (seiza-stacking
    // output 0.83.0, where a wide mosaic's background drifts less across
    // its panels, theatrus/seiza#607), and for the Seiza 0.73 release
    // (seiza-stacking output 0.85.0, where a frame whose EXPTIME is zero
    // keeps its exposure, theatrus/seiza#631, and seiza-background 0.5.2),
    // and for the Seiza 0.73.3 release (seiza-stacking output 0.87.0,
    // where a mosaic with one poor panel start keeps its lens correction,
    // theatrus/seiza#636, and stacks that share no common field can be
    // fused, theatrus/seiza#643);
    // each recomposes every color build.
    assert_eq!(
        id,
        "c45da9ad34b5d904f3f06a019236f4bf7a61fb77e0c9fd2c9e8619816667333b"
    );
}

#[test]
fn rc_astro_on_the_color_channels_changes_the_job_id_only_when_set() {
    let request: StackColorRequest = serde_json::from_value(serde_json::json!({
        "target_id": 1, "kind": "rgb", "processing": {}
    }))
    .unwrap();
    // Processing without the field is written without it, so a build
    // from an earlier release keeps its id.
    let encoded = serde_json::to_value(request.processing.as_ref().unwrap()).unwrap();
    assert!(encoded.get("color_rc_astro").is_none());
    let id = |color_rc_astro_id| {
        color_job_id(&ColorJobIdentity {
            database_id: &DatabaseId::from("db"),
            project_id: ProjectId(1),
            request: &request,
            label: "RGB",
            channel_tools_input_id: None,
            color_rc_astro_id,
            background_protection: &BTreeMap::new(),
            color_calibration_basis: None,
            sources: &[],
        })
        .unwrap()
    };
    let (first, second) = ("f".repeat(64), "0".repeat(64));
    assert_ne!(id(None), id(Some(&first)));
    assert_ne!(id(Some(&first)), id(Some(&second)));
}

#[test]
fn the_job_id_follows_the_tools_and_whether_they_come_from_the_cards() {
    let sources = vec![
        channel(StackColorRole::Red, "R", "red", false),
        channel(StackColorRole::Green, "G", "green", false),
        channel(StackColorRole::Blue, "B", "blue", false),
    ];
    let protection = BTreeMap::new();
    let id = |processing: StackColorProcessing| {
        let request = StackColorRequest {
            comet: false,
            combination: None,
            automatic_palette: false,
            stars: None,
            target_id: StackTarget(7),
            kind: StackColorKind::Rgb,
            palette: None,
            force: false,
            crop: StackColorCrop::None,
            processing: Some(processing),
            input_sources: BTreeMap::new(),
        };
        color_job_id(&ColorJobIdentity {
            database_id: &DatabaseId::from("db"),
            project_id: ProjectId(3),
            request: &request,
            label: "RGB",
            channel_tools_input_id: None,
            color_rc_astro_id: None,
            background_protection: &protection,
            color_calibration_basis: None,
            sources: &sources,
        })
        .unwrap()
    };
    let with = |input_processing, fwhm| StackColorProcessing {
        input_processing,
        input_deconvolutions: BTreeMap::from([(StackColorRole::Red, deconvolution(fwhm))]),
        ..defaults()
    };
    // A finished job is reused as it stands, and it records whether it
    // follows the cards, so the two choices are two jobs.
    assert_ne!(
        id(with(ColorInputProcessing::Own, 2.5)),
        id(with(ColorInputProcessing::Channels, 2.5))
    );
    // An own build written before the choice existed keeps its id: the
    // field is left out of `own` records.
    assert_eq!(
        id(with(ColorInputProcessing::Own, 2.5)),
        id(StackColorProcessing {
            input_deconvolutions: BTreeMap::from([(StackColorRole::Red, deconvolution(2.5))]),
            ..defaults()
        })
    );
    // A card applying other settings makes another preview.
    assert_ne!(
        id(with(ColorInputProcessing::Channels, 2.5)),
        id(with(ColorInputProcessing::Channels, 3.0))
    );
}

#[test]
fn rgb_star_separation_identity_follows_each_calibration_setting() {
    let settings = StackColorCalibration::default();
    let key = |settings| {
        rgb_star_calibration_key(Some(&color_calibration::plan(
            settings,
            None,
            None,
            None,
            None,
            &crate::color_calibration::tests::NO_SPECTRA,
        )))
        .unwrap()
    };
    let baseline = key(settings);
    assert_ne!(
        baseline,
        key(StackColorCalibration {
            enabled: false,
            ..settings
        })
    );
    assert_ne!(
        baseline,
        key(StackColorCalibration {
            neutralize_background: false,
            ..settings
        })
    );
    assert_ne!(
        baseline,
        key(StackColorCalibration {
            white_reference: color_calibration::StackColorWhiteReference::BpRp(0.65),
            ..settings
        })
    );
    assert_eq!(baseline, key(settings));
}

#[test]
fn the_cache_key_follows_color_calibration_settings_and_basis() {
    let sources = vec![
        channel(StackColorRole::Red, "R", "red", false),
        channel(StackColorRole::Green, "G", "green", false),
        channel(StackColorRole::Blue, "B", "blue", false),
    ];
    let mut processing = defaults();
    resolve_color_calibration(StackColorKind::Rgb, false, &mut processing);
    let request = |processing: StackColorProcessing| StackColorRequest {
        comet: false,
        combination: None,
        automatic_palette: false,
        stars: None,
        target_id: StackTarget(7),
        kind: StackColorKind::Rgb,
        palette: None,
        force: false,
        crop: StackColorCrop::None,
        processing: Some(processing),
        input_sources: BTreeMap::new(),
    };
    let protection = BTreeMap::new();
    let id = |request: &StackColorRequest, basis: Option<&StackColorCalibrationBasis>| {
        color_job_id(&ColorJobIdentity {
            database_id: &DatabaseId::from("db"),
            project_id: ProjectId(3),
            request,
            label: "RGB",
            channel_tools_input_id: None,
            color_rc_astro_id: None,
            background_protection: &protection,
            color_calibration_basis: basis,
            sources: &sources,
        })
        .unwrap()
    };
    let basis = calibration_basis(10);
    let calibrated = request(processing.clone());
    let baseline = id(&calibrated, Some(&basis));
    assert_eq!(baseline, id(&calibrated, Some(&calibration_basis(10))));

    // A reinstalled catalog, or none at all, is a different preview.
    assert_ne!(baseline, id(&calibrated, Some(&calibration_basis(11))));
    let unsolved = StackColorCalibrationBasis {
        solution_fingerprint: None,
        ..basis.clone()
    };
    assert_ne!(baseline, id(&calibrated, Some(&unsolved)));

    let mut neutral_sky_off = processing.clone();
    neutral_sky_off.color_calibration = Some(StackColorCalibration {
        neutralize_background: false,
        ..StackColorCalibration::default()
    });
    assert_ne!(baseline, id(&request(neutral_sky_off), Some(&basis)));

    let mut off = processing;
    off.color_calibration = Some(StackColorCalibration {
        enabled: false,
        ..StackColorCalibration::default()
    });
    assert_ne!(baseline, id(&request(off), None));
}

#[test]
fn color_input_cache_identity_ignores_stretch_edits() {
    let sources = [
        StackColorRole::Red,
        StackColorRole::Green,
        StackColorRole::Blue,
    ]
    .into_iter()
    .enumerate()
    .map(|(index, role)| StackColorSource {
        role,
        filter_name: role.label().into(),
        label: role.label().into(),
        exposure_group: None,
        job_id: format!("{index:064x}"),
        group_index: 0,
        artifact_revision: format!("revision-{index}"),
        accepted_frames: 4,
        wbpp: false,
        total_exposure_seconds: Some(1200.0),
        reference_image_id: Some(ImageId(index as i32 + 1)),
        sky_orientation: Some(stack_orientation(
            100,
            80,
            seiza_stacking::AffineTransform::IDENTITY,
        )),
        registration_transform: None,
    })
    .collect::<Vec<_>>();
    let mut first = StackColorProcessing::default();
    first.input_deconvolutions.insert(
        StackColorRole::Green,
        seiza_deconvolution::DeconvolutionConfig::conservative(3.1),
    );
    first.input_stretches.insert(
        StackColorRole::Red,
        vec![crate::stretch::StackStretchRequest {
            model: seiza_stretch::StretchModel::Identity,
            color_strategy: seiza_stretch::ColorStrategy::Linked,
        }],
    );
    let mut changed_stretch = first.clone();
    changed_stretch
        .output_stretches
        .push(crate::stretch::StackStretchRequest {
            model: seiza_stretch::StretchModel::AutoMtf(seiza_stretch::StretchParams {
                target_median: 0.3,
                shadows_clip: -2.8,
            }),
            color_strategy: seiza_stretch::ColorStrategy::Linked,
        });
    let protection = BTreeMap::new();
    let first_id = color_input_cache_id(
        &DatabaseId::from("db"),
        ProjectId(2),
        StackTarget(3),
        &first,
        &sources,
        &protection,
        &BTreeMap::new(),
    )
    .unwrap();
    let changed_stretch_id = color_input_cache_id(
        &DatabaseId::from("db"),
        ProjectId(2),
        StackTarget(3),
        &changed_stretch,
        &sources,
        &protection,
        &BTreeMap::new(),
    )
    .unwrap();
    let mut reduced = first.clone();
    reduced.narrowband = Some(narrowband::NarrowbandProcessing {
        star_reduction: 0.5,
        rgb_star_stretch: Some(3.0),
        ..Default::default()
    });
    assert_eq!(
        first_id,
        color_input_cache_id(
            &DatabaseId::from("db"),
            ProjectId(2),
            StackTarget(3),
            &reduced,
            &sources,
            &protection,
            &BTreeMap::new()
        )
        .unwrap()
    );
    let mut changed_linear = first;
    changed_linear
        .input_deconvolutions
        .get_mut(&StackColorRole::Green)
        .unwrap()
        .amount = 0.5;
    let changed_linear_id = color_input_cache_id(
        &DatabaseId::from("db"),
        ProjectId(2),
        StackTarget(3),
        &changed_linear,
        &sources,
        &protection,
        &BTreeMap::new(),
    )
    .unwrap();
    let changed_protection = BTreeMap::from([(
        StackColorRole::Red,
        StackBackgroundProtection {
            reference_image_id: ImageId(1),
            catalog_version: Some("catalog-v2".into()),
            object_names: vec!["California Nebula".into()],
            region_count: 1,
            region_fingerprint: "changed-region".into(),
        },
    )]);
    let changed_protection_id = color_input_cache_id(
        &DatabaseId::from("db"),
        ProjectId(2),
        StackTarget(3),
        &changed_stretch,
        &sources,
        &changed_protection,
        &BTreeMap::new(),
    )
    .unwrap();

    assert_eq!(first_id, changed_stretch_id);
    assert_ne!(first_id, changed_linear_id);
    assert_ne!(first_id, changed_protection_id);
}
