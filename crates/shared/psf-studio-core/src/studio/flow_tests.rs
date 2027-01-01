use super::flow_operations as op;
use super::*;
use serde_json::{json, Map, Value};

/// The settings of PSF Guard's built-in default color setup.
fn default_settings() -> Value {
    serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap()
}

/// A value that stands for "not set": absent, null, or an empty map or list.
fn is_unset(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::Object(map)) => map.is_empty(),
        Some(Value::Array(list)) => list.is_empty(),
        Some(_) => false,
    }
}

/// Whether two sets of settings mean the same: equal once every key that
/// stands for "not set" is left out. PSF Guard writes an empty map for some
/// unset settings and leaves others out.
fn same_settings(a: &Value, b: &Value) -> bool {
    fn set_keys(value: &Value) -> Map<String, Value> {
        value
            .as_object()
            .map(|map| {
                map.iter()
                    .filter(|(_, value)| !is_unset(Some(value)))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
    set_keys(a) == set_keys(b)
}

const SHO: [&str; 3] = ["sii", "ha", "oiii"];

fn names(document: &Document, stage: StageKind) -> Vec<String> {
    document
        .stage(stage)
        .steps
        .iter()
        .map(|step| match &step.band {
            Some(band) => format!("{} ({band})", step.kind.name()),
            None => step.kind.name().to_string(),
        })
        .collect()
}

#[test]
fn the_default_setup_becomes_psf_guards_flow() {
    let document = document_from_color_setup("Default", &default_settings(), &SHO).unwrap();

    assert_eq!(
        names(&document, StageKind::Sources),
        [
            "Channel stack (sii)",
            "Channel stack (ha)",
            "Channel stack (oiii)"
        ]
    );
    // The choice that inputs follow their cards, which decides their tools,
    // then the background, then color calibration: the order the pipeline's
    // phases run.
    assert_eq!(
        names(&document, StageKind::Linear),
        [op::FOLLOW_CHANNELS, op::BACKGROUND, op::COLOR_CALIBRATION]
    );
    // The card's channels first, in its order, then the channels the setup
    // saved that this card lacks.
    assert_eq!(
        names(&document, StageKind::Stretch),
        [
            "Stretch (sii)",
            "Stretch (ha)",
            "Stretch (oiii)",
            "Stretch (blue)",
            "Stretch (green)",
            "Stretch (luminance)",
            "Stretch (red)",
        ]
    );
    assert!(document.stage(StageKind::Finish).steps.is_empty());
    let layers: Vec<&str> = document
        .layers()
        .iter()
        .map(|layer| layer.name.as_str())
        .collect();
    // The layers are the SHO palette's, whatever order the card lists them
    // in, bottom first: the list reads SII, Ha, OIII from the top.
    assert_eq!(layers, ["OIII as blue", "Ha as green", "SII as red"]);

    // A step holds PSF Guard's own settings, untouched.
    let stretch = &document.stage(StageKind::Stretch).steps[1];
    let StepKind::Operation { settings, .. } = &stretch.kind else {
        panic!("a stretch is an operation");
    };
    assert_eq!(settings["model"]["type"], "auto-mtf");
    assert_eq!(settings["model"]["target_median"], 0.2);
    assert_eq!(settings["model"]["shadows_clip"], -2.8);
}

#[test]
fn a_setup_comes_back_from_its_document_unchanged() {
    let original = default_settings();
    let document = document_from_color_setup("Default", &original, &SHO).unwrap();
    let back = color_setup_from_document(&document).unwrap();
    assert!(same_settings(&back, &original), "{back:#}");

    // And through a save and a load of the document.
    let loaded = Document::from_json(&document.to_json()).unwrap();
    let back = color_setup_from_document(&loaded).unwrap();
    assert!(same_settings(&back, &original));
}

#[test]
fn every_kind_of_setting_survives_the_round_trip() {
    let mut settings = default_settings();
    let object = settings.as_object_mut().unwrap();
    object.insert(
        "input_deconvolutions".into(),
        json!({ "ha": { "psf_fwhm_pixels": 3.1, "iterations": 4, "amount": 0.35,
                        "noise_fraction": 0.001, "max_correction": 2.0 } }),
    );
    object.insert(
        "input_rc_astro".into(),
        json!({
            "oiii": { "steps": [{ "provider": "bxt", "parameters": { "sharpen_stars": 0.25 } }] },
            "ha": { "steps": [{ "provider": "nxt", "parameters": { "denoise": 0.9 } }] },
        }),
    );
    object.insert("emission".into(), json!({ "ha_amount": 0.6 }));
    object.insert(
        "color_rc_astro".into(),
        json!({ "steps": [{ "provider": "nxt", "parameters": { "denoise": 0.5 } }] }),
    );
    object.insert(
        "narrowband".into(),
        json!({ "palette": "foraxx_sho", "green_reduction": 0.4 }),
    );
    object.insert(
        "output_stretches".into(),
        json!([{ "model": { "type": "ghs", "d": 2.0 } }, { "model": { "type": "identity" } }]),
    );
    // Two stretches on one channel, in order.
    object["input_stretches"]["ha"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "model": { "type": "asinh", "strength": 40.0 } }));
    // A setting from a newer PSF Guard.
    object.insert("future_setting".into(), json!({ "enabled": true }));

    let document = document_from_color_setup("Everything", &settings, &SHO).unwrap();
    assert_eq!(
        names(&document, StageKind::Linear),
        [
            op::FOLLOW_CHANNELS.to_string(),
            "Deconvolution (ha)".to_string(),
            "Noise reduction (ha)".to_string(),
            "Sharpening (oiii)".to_string(),
            op::BACKGROUND.to_string(),
            op::EMISSION.to_string(),
            // PSF Guard's color tools run on the narrowband lines together.
            "Noise reduction (lines)".to_string(),
            op::COLOR_CALIBRATION.to_string(),
        ]
    );
    assert_eq!(
        names(&document, StageKind::Stretch)[..4],
        [
            "Stretch (sii)",
            "Stretch (ha)",
            "Stretch (ha)",
            "Stretch (oiii)"
        ]
    );
    assert_eq!(
        names(&document, StageKind::Stretch).last().unwrap(),
        op::NARROWBAND
    );
    // The output stretches are adjustment layers on top of the stack.
    let top: Vec<&str> = document
        .layers()
        .iter()
        .rev()
        .take(2)
        .map(|layer| layer.name.as_str())
        .collect();
    assert_eq!(top, [op::OUTPUT_STRETCH, op::OUTPUT_STRETCH]);

    let back = color_setup_from_document(&document).unwrap();
    assert!(same_settings(&back, &settings), "{back:#}");
    assert_eq!(back["future_setting"]["enabled"], true);
    // The order of a channel's stretches, and of the output stretches, holds.
    assert_eq!(back["input_stretches"]["ha"][1]["model"]["type"], "asinh");
    assert_eq!(back["output_stretches"][0]["model"]["type"], "ghs");
}

#[test]
fn a_step_turned_off_leaves_the_settings() {
    let mut settings = default_settings();
    settings.as_object_mut().unwrap().insert(
        "input_deconvolutions".into(),
        json!({ "ha": { "psf_fwhm_pixels": 3.1 } }),
    );
    let mut document = document_from_color_setup("Default", &settings, &SHO).unwrap();
    let deconvolution = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == op::DECONVOLUTION)
        .unwrap()
        .id;
    document.set_step_enabled(deconvolution, false);
    let back = color_setup_from_document(&document).unwrap();
    assert!(back.get("input_deconvolutions").is_none());
    assert!(same_settings(&back, &default_settings()));
}

#[test]
fn steps_studio_adds_stay_out_of_psf_guards_settings() {
    let original = default_settings();
    let mut document = document_from_color_setup("Default", &original, &SHO).unwrap();
    document.add_picture_step(StepRecord::new(StepKind::Operation {
        operation: "Curves".to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: json!({ "amount": 0.5 }),
    }));
    let back = color_setup_from_document(&document).unwrap();
    assert!(same_settings(&back, &original));
}

#[test]
fn a_channel_the_setup_did_not_save_gets_the_shared_stretch() {
    // Every saved channel has the same stretch, so a new channel follows it.
    let document =
        document_from_color_setup("Default", &default_settings(), &["nii", "ha"]).unwrap();
    assert_eq!(names(&document, StageKind::Stretch)[0], "Stretch (nii)");

    // Saved channels that differ give a new channel nothing to follow.
    let mut settings = default_settings();
    settings["input_stretches"]["ha"][0]["model"]["target_median"] = json!(0.3);
    let document = document_from_color_setup("Mixed", &settings, &["nii", "ha"]).unwrap();
    assert_eq!(names(&document, StageKind::Stretch)[0], "Stretch (ha)");
}

#[test]
fn settings_of_the_wrong_shape_are_refused() {
    for bad in [
        json!([1, 2]),
        json!({ "input_stretches": [] }),
        json!({ "input_stretches": { "ha": {} } }),
        json!({ "output_stretches": {} }),
        json!({ "input_deconvolutions": 3 }),
    ] {
        assert!(
            matches!(
                document_from_color_setup("Bad", &bad, &SHO),
                Err(StudioError::Document(_))
            ),
            "{bad}"
        );
    }
}

#[test]
fn studio_starts_from_the_layered_hdr_stretch_and_keeps_a_chosen_one() {
    let settings: Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
    let mut document = document_from_color_setup("Default", &settings, &["ha", "oiii"]).unwrap();
    let kinds = |document: &Document| -> Vec<String> {
        document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .filter(|step| step.kind.name() == op::STRETCH)
            .filter_map(|step| match &step.kind {
                StepKind::Operation { settings, .. } => {
                    Some(settings["model"]["type"].as_str()?.to_string())
                }
                _ => None,
            })
            .collect()
    };
    assert!(kinds(&document).iter().all(|kind| kind == "auto-mtf"));
    // One stretch a person chose stays.
    let first = document.stage(StageKind::Stretch).steps[0].id;
    document.set_step_settings(
        first,
        serde_json::json!({ "model": { "type": "asinh", "black": 0.0, "white": 1.0, "strength": 50.0 } }),
    );
    document.use_starting_stretch();
    let after = kinds(&document);
    assert_eq!(after[0], "asinh");
    assert!(after[1..].iter().all(|kind| kind == "layered-hdr"));
    assert_eq!(stretched_channel("ha"), "ha@stretched");
    // PSF Guard's settings take the layered stretch as any other.
    assert!(color_setup_from_document(&document).is_ok());
    // An input with a stretch gets a later one of a kind drawn from
    // samples; an input with none starts as Layered, HDR, with every
    // setting written out.
    let later = document.new_stretch_settings(Some("oiii"));
    assert_eq!(later, super::starting_later_stretch_settings());
    assert_eq!(later["model"]["type"], "ghs");
    let first = document.new_stretch_settings(Some("file"));
    assert_eq!(first, super::starting_settings(op::STRETCH));
    assert_eq!(first["model"], super::new_stretch("layered-hdr"));
    assert_eq!(first["model"]["core_compression"], 0.7);
    assert_eq!(first["model"]["knee"], 0.75);
}

fn plain_step(name: &str, band: Option<&str>, settings: Value) -> StepRecord {
    let step = StepRecord::new(StepKind::Operation {
        operation: name.to_string(),
        accepts: crate::image_steps::Accepts::Linear,
        settings,
    });
    match band {
        Some(band) => step.for_band(band),
        None => step,
    }
}

fn linear_names(document: &Document) -> Vec<String> {
    names(document, StageKind::Linear)
}

#[test]
fn a_chain_of_tools_opens_as_one_step_per_tool() {
    let mut document = document_from_color_setup("Old", &default_settings(), &SHO).unwrap();
    let chain = json!({ "steps": [
        { "provider": "bxt", "parameters": { "sharpen_stars": 0.3 } },
        { "provider": "nxt" },
        { "tool": "sxt" },
    ] });
    let mut ha = plain_step(op::RC_ASTRO_INPUT, Some("ha"), chain);
    ha.enabled = false;
    let ha_id = ha.id;
    // PSF Guard's color tools, with no band, as older documents kept them.
    let color = plain_step(
        op::RC_ASTRO_COLOR,
        None,
        json!({ "steps": [{ "provider": "nxt", "parameters": {} }] }),
    );
    document.insert_step(StageKind::Linear, 1, ha).unwrap();
    document
        .insert_step(StageKind::Linear, usize::MAX, color)
        .unwrap();

    let opened = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(
        linear_names(&opened),
        [
            op::FOLLOW_CHANNELS.to_string(),
            "Sharpening (ha)".to_string(),
            "Noise reduction (ha)".to_string(),
            "Star removal (ha)".to_string(),
            op::BACKGROUND.to_string(),
            op::COLOR_CALIBRATION.to_string(),
            "Noise reduction (lines)".to_string(),
        ]
    );
    let steps = &opened.stage(StageKind::Linear).steps;
    // The first tool keeps the old step's id, and every tool whether it
    // was on.
    assert_eq!(steps[1].id, ha_id);
    assert!(steps[1..4].iter().all(|step| !step.enabled));
    assert_eq!(
        tool_of(&steps[1]).unwrap()["parameters"]["sharpen_stars"],
        0.3
    );
    // A chain's older `tool` key reads as the provider, and a tool with no
    // settings gets an empty set.
    assert_eq!(tool_of(&steps[3]).unwrap()["provider"], "sxt");
    assert_eq!(tool_of(&steps[2]).unwrap()["parameters"], json!({}));
    // Opened again, nothing changes; and the old document opened twice
    // gives its steps the same ids, as the app and a store's preparation
    // each open it.
    assert_eq!(Document::from_json(&opened.to_json()).unwrap(), opened);
    assert_eq!(Document::from_json(&document.to_json()).unwrap(), opened);
    let ids: std::collections::BTreeSet<_> = steps.iter().map(|step| step.id).collect();
    assert_eq!(ids.len(), steps.len());
}

#[test]
fn a_new_tool_goes_in_a_chains_order_before_the_background() {
    let mut document = Document::new("Order");
    for step in [
        plain_step(op::DECONVOLUTION, Some("ha"), json!({})),
        plain_step(op::BACKGROUND, None, json!({})),
        plain_step(op::COLOR_CALIBRATION, None, json!({})),
    ] {
        document
            .insert_step(StageKind::Linear, usize::MAX, step)
            .unwrap();
    }
    // An input with no tool takes its first after its deconvolution; one
    // with neither, before the background.
    assert_eq!(new_tool_step_index(&document, "ha", op::NOISE_REDUCTION), 1);
    assert_eq!(new_tool_step_index(&document, "oiii", op::SHARPENING), 1);
    let noise = tool_step(json!({ "provider": "nxt" })).for_band("ha");
    document.insert_step(StageKind::Linear, 1, noise).unwrap();
    // Sharpening goes before noise reduction, star removal after it.
    assert_eq!(new_tool_step_index(&document, "ha", op::SHARPENING), 1);
    assert_eq!(new_tool_step_index(&document, "ha", op::STAR_REMOVAL), 2);
    // A group's tool follows its members' own.
    assert_eq!(new_tool_step_index(&document, "lines", op::STAR_REMOVAL), 2);
    // A tool moved after the background stays there, and a new tool of a
    // later kind follows it.
    let noise = document.stage(StageKind::Linear).steps[1].id;
    assert!(document.move_step(noise, 2));
    assert_eq!(
        linear_names(&document),
        [
            "Deconvolution (ha)",
            "Background extraction",
            "Noise reduction (ha)",
            "Color calibration",
        ]
    );
    assert_eq!(new_tool_step_index(&document, "ha", op::STAR_REMOVAL), 3);
}

#[test]
fn a_step_moves_past_its_neighbour_in_one_inputs_list() {
    let mut document = Document::new("Move");
    let background = plain_step(op::BACKGROUND, None, json!({}));
    let other = tool_step(json!({ "provider": "nxt" })).for_band("oiii");
    let sharpen = tool_step(json!({ "provider": "bxt" })).for_band("ha");
    let calibration = plain_step(op::COLOR_CALIBRATION, None, json!({}));
    let id = sharpen.id;
    for step in [background, other, sharpen, calibration] {
        document
            .insert_step(StageKind::Linear, usize::MAX, step)
            .unwrap();
    }
    // Earlier past the background, which comes before it in Ha's list;
    // OIII's tool is not in that list and keeps its place.
    assert!(move_linear_step(&mut document, id, "ha", false));
    assert_eq!(
        linear_names(&document),
        [
            "Sharpening (ha)",
            "Background extraction",
            "Noise reduction (oiii)",
            "Color calibration",
        ]
    );
    assert!(!move_linear_step(&mut document, id, "ha", false));
    // Later past the background again, to just after it.
    assert!(move_linear_step(&mut document, id, "ha", true));
    assert_eq!(linear_names(&document)[1], "Sharpening (ha)");
    assert_eq!(linear_names(&document)[0], "Background extraction");
}

#[test]
fn an_inputs_program_lists_what_changes_it_in_order() {
    let mut document = Document::new("Program");
    let background = plain_step(
        op::BACKGROUND,
        None,
        json!({ "config": {}, "strength": 0.5 }),
    );
    let sharpen = tool_step(json!({ "provider": "bxt" })).for_band("ha");
    let stars = tool_step(json!({ "provider": "sxt" })).for_band("lines");
    let red = tool_step(json!({ "provider": "nxt" })).for_band("red");
    for step in [sharpen, background, stars, red] {
        document
            .insert_step(StageKind::Linear, usize::MAX, step)
            .unwrap();
    }
    let operations = |channel: &str| -> Vec<String> {
        input_program(&document, channel)
            .iter()
            .map(|step| step["operation"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        operations("ha"),
        ["Sharpening", "Background extraction", "Star removal"]
    );
    assert_eq!(
        operations("oiii"),
        ["Background extraction", "Star removal"]
    );
    assert_eq!(
        operations("red"),
        ["Background extraction", "Noise reduction"]
    );
    assert!(operations("ha@stars").is_empty());
    // No Linear step runs on a part a star removal kept apart from the
    // stars, whichever inputs the step is for.
    let every = tool_step(json!({ "provider": "nxt" }));
    for part in ["ha@halos", "ha@spikes", "ha@galaxies"] {
        assert!(!changes_input(&every, part), "{part}");
        assert!(operations(part).is_empty(), "{part}");
    }
    assert!(changes_input(&every, "ha@stars"));
    // A star removal's settings say which parts it keeps apart.
    let apart = json!({
        "provider": "starless-model",
        "parameters": { "separate_halos": true, "separate_spikes": false, "halos": 0.5 },
    });
    assert_eq!(separated_parts(&apart), [Made::Halos]);
    assert!(separated_parts(&json!({ "provider": "sxt" })).is_empty());
    assert_eq!(separate_setting(Made::Galaxies), "separate_galaxies");
    // A step after the background took it at its strength, so the strength
    // is part of the program; with nothing after it, the canvas applies it.
    assert_eq!(
        input_program(&document, "ha")[1]["settings"]["strength"],
        0.5
    );
    assert_eq!(operations("luminance"), ["Background extraction"]);
    assert!(input_program(&document, "luminance")[0]["settings"]
        .get("strength")
        .is_none());
}

#[test]
fn rgb_stars_under_the_star_stretch_are_part_of_the_program() {
    let mut document = Document::new("Stars");
    let stars = tool_step(json!({ "provider": "sxt" })).for_band("rgb");
    document
        .insert_step(StageKind::Linear, usize::MAX, stars)
        .unwrap();
    // Without a Star stretch the stars follow their channel's stretch.
    assert!(!stars_follow_star_stretch(&document, "red"));
    let before = input_program(&document, "red");

    document.add_star_stretch("rgb@stars");
    for channel in ["red", "green", "blue"] {
        assert!(stars_follow_star_stretch(&document, channel));
    }
    assert!(!stars_follow_star_stretch(&document, "ha"));
    assert!(!stars_follow_star_stretch(&document, "red@stars"));
    // Adding the Star stretch changes the program, so the store is
    // prepared again with the stars linear.
    let with = input_program(&document, "red");
    assert_ne!(with, before);
    assert_eq!(with.last().unwrap()["operation"], op::STAR_STRETCH);

    // Its amount is drawn live, so it leaves the program as it was.
    let id = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.kind.name() == op::STAR_STRETCH)
        .unwrap()
        .id;
    assert!(document.set_step_settings(id, json!({ "amount": 1.0 })));
    assert_eq!(input_program(&document, "red"), with);

    // Turned off, the stars follow their channel's stretch again.
    document.set_step_enabled(id, false);
    assert_eq!(input_program(&document, "red"), before);
}

/// A step dropped beside another of the same input goes right before or
/// right after it, in its own stage only: a stretch among the stretches, a
/// tool among the Linear steps.
#[test]
fn an_inputs_step_moves_beside_another_in_its_stage() {
    let mut document = Document::new("Order");
    let background = plain_step(op::BACKGROUND, None, json!({ "config": {} }));
    let sharpen = tool_step(json!({ "provider": "bxt" })).for_band("ha");
    let noise = tool_step(json!({ "provider": "nxt" })).for_band("ha");
    let (background_id, sharpen_id, noise_id) = (background.id, sharpen.id, noise.id);
    for step in [sharpen, background, noise] {
        document
            .insert_step(StageKind::Linear, usize::MAX, step)
            .unwrap();
    }
    let first = plain_step(op::STRETCH, Some("ha"), json!({}));
    let second = plain_step(op::STRETCH, Some("ha"), json!({}));
    let (first_id, second_id) = (first.id, second.id);
    for step in [first, second] {
        document
            .insert_step(StageKind::Stretch, usize::MAX, step)
            .unwrap();
    }
    let order = |document: &Document, stage: StageKind| -> Vec<uuid::Uuid> {
        document
            .stage(stage)
            .steps
            .iter()
            .map(|step| step.id)
            .collect()
    };

    // The noise reduction dropped below the sharpening's row runs first.
    assert!(move_input_step_beside(
        &mut document,
        noise_id,
        "ha",
        sharpen_id,
        false
    ));
    assert_eq!(
        order(&document, StageKind::Linear),
        [noise_id, sharpen_id, background_id]
    );
    // Dropped above the background extraction's row, it runs last, past
    // a step it was not next to.
    assert!(move_input_step_beside(
        &mut document,
        noise_id,
        "ha",
        background_id,
        true
    ));
    assert_eq!(
        order(&document, StageKind::Linear),
        [sharpen_id, background_id, noise_id]
    );
    // And back below the sharpening, from the far end.
    assert!(move_input_step_beside(
        &mut document,
        noise_id,
        "ha",
        sharpen_id,
        false
    ));
    assert_eq!(
        order(&document, StageKind::Linear),
        [noise_id, sharpen_id, background_id]
    );
    // A drop that would leave the order as it is changes nothing and is
    // not marked: the noise reduction already runs right before the
    // sharpening.
    assert_eq!(
        input_step_drop_index(&document, noise_id, "ha", sharpen_id, false),
        None
    );
    assert!(!move_input_step_beside(
        &mut document,
        noise_id,
        "ha",
        sharpen_id,
        false
    ));
    // A stretch cannot go among the Linear steps, nor a step beside itself
    // or into another input's list.
    assert!(!move_input_step_beside(
        &mut document,
        first_id,
        "ha",
        noise_id,
        true
    ));
    assert!(!move_input_step_beside(
        &mut document,
        noise_id,
        "ha",
        noise_id,
        true
    ));
    assert!(!move_input_step_beside(
        &mut document,
        noise_id,
        "oiii",
        sharpen_id,
        true
    ));
    // Stretches reorder among themselves, by drop and by Move later.
    assert!(move_input_step_beside(
        &mut document,
        second_id,
        "ha",
        first_id,
        false
    ));
    assert_eq!(order(&document, StageKind::Stretch), [second_id, first_id]);
    assert!(move_linear_step(&mut document, second_id, "ha", true));
    assert_eq!(order(&document, StageKind::Stretch), [first_id, second_id]);
}

/// Another input's step between two of this input's steps does not count
/// as a place: a drop is measured in the input's own list.
#[test]
fn a_drop_beside_a_step_skips_other_inputs_steps() {
    let mut document = Document::new("Order");
    let ha_sharpen = tool_step(json!({ "provider": "bxt" })).for_band("ha");
    let oiii_sharpen = tool_step(json!({ "provider": "bxt" })).for_band("oiii");
    let ha_noise = tool_step(json!({ "provider": "nxt" })).for_band("ha");
    let (sharpen_id, other_id, noise_id) = (ha_sharpen.id, oiii_sharpen.id, ha_noise.id);
    for step in [ha_sharpen, oiii_sharpen, ha_noise] {
        document
            .insert_step(StageKind::Linear, usize::MAX, step)
            .unwrap();
    }
    // In H-alpha's list the noise reduction already runs right after the
    // sharpening, though OIII's step sits between them in the stage.
    assert_eq!(
        input_step_drop_index(&document, noise_id, "ha", sharpen_id, true),
        None
    );
    // Below the sharpening's row, it runs first.
    assert!(move_input_step_beside(
        &mut document,
        noise_id,
        "ha",
        sharpen_id,
        false
    ));
    let order: Vec<_> = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .map(|step| step.id)
        .collect();
    assert_eq!(order, [noise_id, sharpen_id, other_id]);
}

/// A Linear fit fits to the input its Fit to setting names when the
/// picture has it, to green or H-alpha when it names none, and to the
/// first input of the group the picture has when it has neither.
#[test]
fn a_linear_fit_fits_to_the_input_chosen_or_to_the_group_s_usual_one() {
    let names = |channels: &[&str]| -> Vec<String> {
        channels.iter().map(|channel| channel.to_string()).collect()
    };
    let lines = names(&["ha", "oiii", "sii"]);
    let reference =
        |band: &str, settings: Value, channels: &[String]| fit_reference(band, &settings, channels);
    assert_eq!(reference("lines", json!({}), &lines).as_deref(), Some("ha"));
    assert_eq!(
        reference("lines", Value::Null, &lines).as_deref(),
        Some("ha")
    );
    assert_eq!(
        reference("lines", json!({ "reference": "oiii" }), &lines).as_deref(),
        Some("oiii")
    );
    assert_eq!(
        reference("rgb", json!({}), &names(&["red", "green", "blue"])).as_deref(),
        Some("green")
    );
    // An input the picture lacks, or one of another group, is not fitted
    // to: the usual one is, or the first the picture has.
    let two = names(&["oiii", "sii"]);
    assert_eq!(
        reference("lines", json!({ "reference": "ha" }), &two).as_deref(),
        Some("sii")
    );
    assert_eq!(
        reference("lines", json!({ "reference": "green" }), &lines).as_deref(),
        Some("ha")
    );
    // A further set of stacks is fitted to its own input of that role.
    let second = names(&["ha.2", "oiii.2"]);
    assert_eq!(
        reference("lines.2", json!({ "reference": "oiii" }), &second).as_deref(),
        Some("oiii.2")
    );
    // One input is nothing to fit, and a single input is no group.
    assert_eq!(reference("lines", json!({}), &names(&["ha"])), None);
    assert_eq!(reference("ha", json!({}), &lines), None);
}

/// A stack's empty edges are left out unless a person keeps them. The
/// choice is a setting of the stack's own step, and an input's program
/// lists it only when the edges are kept, so a store prepared before the
/// choice existed still matches its document.
#[test]
fn keeping_a_stack_s_empty_edges_is_part_of_its_program() {
    let mut document = document_from_color_setup(
        "Field",
        &json!({ "preset": "sho" }),
        &["ha", "oiii", "sii", "ha.2"],
    )
    .unwrap();
    assert!(!keeps_empty_edges(&document, "ha"));
    let before = input_program(&document, "ha");
    assert!(before
        .iter()
        .all(|entry| entry["operation"] != op::CHANNEL_STACK));

    // Nothing changes when the stack is already read that way, or the
    // picture has no such input.
    assert!(!document.keep_empty_edges("ha", false));
    assert!(!document.keep_empty_edges("red", true));

    assert!(document.keep_empty_edges("ha", true));
    assert!(keeps_empty_edges(&document, "ha"));
    let kept = input_program(&document, "ha");
    assert_eq!(
        kept[0],
        json!({ "operation": op::CHANNEL_STACK, "settings": "empty edges kept" })
    );
    assert_eq!(kept[1..], before[..]);
    // Each stack has its own setting: another line and hydrogen's second
    // stack are read as before.
    assert!(!keeps_empty_edges(&document, "oiii"));
    assert!(!keeps_empty_edges(&document, "ha.2"));
    // The stars taken from the stack follow its setting, and their own
    // program does not list it: the stack's program already does.
    assert!(keeps_empty_edges(&document, &stars_channel("ha")));
    assert!(input_program(&document, &stars_channel("ha"))
        .iter()
        .all(|entry| entry["operation"] != op::CHANNEL_STACK));

    // The choice is a setting of the stack's own step.
    let StepKind::Operation { settings, .. } = &source_step(&document, "ha").unwrap().kind else {
        panic!("a stack's step is an operation");
    };
    assert_eq!(settings[EMPTY_EDGES_KEY], EMPTY_EDGES_KEPT);
    assert!(document.keep_empty_edges("ha", false));
    assert_eq!(input_program(&document, "ha"), before);
}

/// A super luminance is named for luminance and adds luminance, red, green
/// and blue of its set. With no luminance stack, the sum of the colors is
/// named for red. Each needs the stack it is named for and one more.
#[test]
fn a_sum_of_broadband_stacks_adds_luminance_and_the_colors_of_its_set() {
    let names = |channels: &[&str]| -> Vec<String> {
        channels.iter().map(|channel| channel.to_string()).collect()
    };
    let channels = names(&["luminance", "red", "green", "blue", "ha", "red.2", "blue.2"]);
    assert_eq!(sum_input(SUPER_LUMINANCE_LEVEL, 1), "luminance@sum");
    assert_eq!(
        sum_inputs("luminance@sum", &channels),
        Some(names(&["luminance", "red", "green", "blue"]))
    );
    assert_eq!(
        sum_inputs("red@sum", &channels),
        Some(names(&["red", "green", "blue"]))
    );
    assert_eq!(
        sum_inputs("red.2@sum", &channels),
        Some(names(&["red.2", "blue.2"]))
    );
    // Luminance alone, or the colors with no luminance, make no super
    // luminance; green and blue with no red make no sum.
    assert_eq!(
        sum_inputs("luminance@sum", &names(&["luminance", "ha"])),
        None
    );
    assert_eq!(sum_inputs("luminance@sum", &names(&["red", "green"])), None);
    assert_eq!(sum_inputs("luminance.2@sum", &channels), None);
    assert_eq!(sum_inputs("red@sum", &names(&["green", "blue"])), None);
    assert_eq!(sum_inputs("green@sum", &channels), None);
    // A picture is offered the super luminance when it has a luminance
    // stack, and the sum of the colors when it has none.
    assert_eq!(
        broadband_sum_input(&channels, 1).as_deref(),
        Some("luminance@sum")
    );
    assert_eq!(
        broadband_sum_input(&names(&["red", "green", "blue"]), 1).as_deref(),
        Some("red@sum")
    );
    assert_eq!(
        broadband_sum_input(&channels, 2).as_deref(),
        Some("red.2@sum")
    );
    assert_eq!(broadband_sum_input(&names(&["ha", "oiii"]), 1), None);

    let mut document = document_from_color_setup(
        "Field",
        &serde_json::json!({}),
        &["luminance", "red", "green", "blue"],
    )
    .unwrap();
    assert_eq!(
        document.add_sum("luminance@sum").as_deref(),
        Some("luminance@sum")
    );
    assert_eq!(document.input_label("luminance@sum"), "Super luminance");
    assert_eq!(
        crate::studio::input_label("red@sum", None),
        "Synthetic luminance from RGB"
    );
    // The sum is white on a new layer, though it is named for a stack that
    // has a color.
    assert_eq!(Document::default_tone("red@sum").1, 0.0);
    assert_eq!(Document::default_tone("red@stars").1, 1.0);
    // Each stack the sum adds keeps its last linear state for it.
    for stack in ["luminance", "red", "green", "blue"] {
        assert!(super::flow::bakes_last_state(&document, stack), "{stack}");
    }
    assert!(document.remove_sum("luminance@sum"));
    assert!(!document.channels().contains(&"luminance@sum".to_string()));
}

/// A sum of lines is named for hydrogen of its set of stacks, and adds
/// the lines of that set alone. It needs hydrogen and one line more.
#[test]
fn a_line_sum_adds_the_lines_of_its_own_set() {
    let names = |channels: &[&str]| -> Vec<String> {
        channels.iter().map(|channel| channel.to_string()).collect()
    };
    assert_eq!(line_sum_input(1), "ha@sum");
    assert_eq!(line_sum_input(2), "ha.2@sum");
    let channels = names(&["ha", "oiii", "sii", "ha.2", "oiii.2", "red"]);
    assert_eq!(
        sum_inputs("ha@sum", &channels),
        Some(names(&["sii", "ha", "oiii"]))
    );
    assert_eq!(
        sum_inputs("ha.2@sum", &channels),
        Some(names(&["ha.2", "oiii.2"]))
    );
    assert_eq!(sum_inputs("ha@sum", &names(&["ha", "red"])), None);
    assert_eq!(sum_inputs("ha@sum", &names(&["oiii", "sii"])), None);
    assert_eq!(sum_inputs("oiii@sum", &channels), None);
    assert_eq!(sum_inputs("ha", &channels), None);
    // The sum is an input no tool runs on, and only its own Weighted sum
    // step changes it.
    let mut document = document_from_color_setup(
        "Field",
        &serde_json::json!({}),
        &["ha", "oiii", "ha.2", "oiii.2"],
    )
    .unwrap();
    assert_eq!(document.add_line_sum(2).as_deref(), Some("ha.2@sum"));
    assert_eq!(document.input_label("ha.2@sum"), "Synthetic luminance 2");
    let program = input_program(&document, "ha.2@sum");
    assert_eq!(program.len(), 1);
    assert_eq!(program[0]["operation"], flow_operations::LINE_SUM);
    assert!(input_program(&document, "ha@sum").is_empty());
    // While set 2 is prepared its sum goes by the plain name, and the
    // first set's sum is not for that set.
    assert_eq!(
        band_in_set("ha.2@sum", 2, &["ha", "oiii"]).as_deref(),
        Some("ha@sum")
    );
    assert_eq!(band_in_set("ha@sum", 2, &["ha", "oiii"]), None);
    assert_eq!(
        band_in_set("ha@sum", 1, &["ha", "oiii"]).as_deref(),
        Some("ha@sum")
    );
    // A step a person removed is added again, and the rest stays.
    let step = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == flow_operations::LINE_SUM)
        .unwrap()
        .id;
    document.remove_step(step);
    assert!(input_program(&document, "ha.2@sum").is_empty());
    assert_eq!(document.add_line_sum(2).as_deref(), Some("ha.2@sum"));
    assert_eq!(input_program(&document, "ha.2@sum").len(), 1);
    assert!(document.remove_line_sum(2));
    assert!(!document.channels().contains(&"ha.2@sum".to_string()));
    assert!(!document.remove_line_sum(2));
}

/// A stack keeps its last linear state for each line whose continuum is made
/// from it: which stacks those are depends on whose colors are followed.
#[test]
fn the_stacks_under_a_line_follow_the_continuum_method() {
    let under = |emission: serde_json::Value| {
        let channels = ["ha", "red", "green", "blue"];
        let document = document_from_color_setup(
            "Field",
            &serde_json::json!({ "emission": emission }),
            &channels,
        )
        .unwrap();
        channels.map(|channel| super::flow::bakes_last_state(&document, channel))
    };
    assert_eq!(under(serde_json::json!({})), [true, true, false, false]);
    let by = |colors: &str| under(serde_json::json!({ "color": { "colors": colors } }));
    assert_eq!(by("stars"), [true, true, true, false]);
    assert_eq!(by("galaxy"), [true; 4]);
}
