use serde_json::Value;
use uuid::Uuid;

use super::*;

fn document(channels: &[&str], recipe: &str) -> Document {
    let settings: Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
    let mut document = document_from_color_setup("Default", &settings, channels).unwrap();
    let recipe = RECIPES.iter().find(|known| known.name == recipe).unwrap();
    assert!(document.use_recipe(recipe, &names(channels)));
    document
}

/// An LRGB picture with the stars of red, green and blue over it.
fn lrgb_with_stars(channels: &[&str]) -> Document {
    let mut document = document(channels, "LRGB");
    document
        .add_part(PartKind::ColorStars, &names(channels))
        .unwrap();
    document
}

fn names(channels: &[&str]) -> Vec<String> {
    channels.iter().map(|channel| channel.to_string()).collect()
}

fn partial(name: &str) -> &'static PartialRecipe {
    PARTIAL_RECIPES
        .iter()
        .find(|recipe| recipe.name == name)
        .unwrap()
}

/// The partial recipes a picture can take, each with whether the picture
/// has what it makes.
fn offered(document: &Document, channels: &[&str]) -> Vec<(&'static str, bool)> {
    let inputs = names(channels);
    document
        .partial_recipes_for(&inputs)
        .into_iter()
        .map(|recipe| (recipe.name, document.has_partial_recipe(recipe, &inputs)))
        .collect()
}

/// What each part shows, bottom part first: its name and its layers' bands.
fn parts(document: &Document) -> Vec<(String, Vec<String>)> {
    document
        .parts()
        .into_iter()
        .map(|part| {
            let shown = document
                .group_members(part.id)
                .filter_map(|layer| match &layer.source {
                    LayerSource::Band { band } => Some(band.clone()),
                    _ => None,
                })
                .collect();
            (part.name.clone(), shown)
        })
        .collect()
}

fn part_names(document: &Document) -> Vec<String> {
    parts(document).into_iter().map(|(name, _)| name).collect()
}

/// The kind of each input's first Stretch step.
fn stretch_kinds(document: &Document) -> Vec<(String, String)> {
    let mut seen = Vec::new();
    for step in &document.stage(StageKind::Stretch).steps {
        if step.kind.name() != "Stretch" {
            continue;
        }
        let (Some(band), StepKind::Operation { settings, .. }) = (&step.band, &step.kind) else {
            continue;
        };
        if seen.iter().all(|(known, _)| known != band) {
            seen.push((
                band.clone(),
                settings["model"]["type"].as_str().unwrap().to_string(),
            ));
        }
    }
    seen
}

fn first_stretch(document: &Document, input: &str) -> (Uuid, Value) {
    document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.kind.name() == "Stretch" && step.band.as_deref() == Some(input))
        .and_then(|step| match &step.kind {
            StepKind::Operation { settings, .. } => Some((step.id, settings.clone())),
            _ => None,
        })
        .unwrap()
}

/// Adds a Curves layer on top of every layer and returns its id.
fn add_curves(document: &mut Document) -> Uuid {
    let curves = LayerRecord::new(
        "Curves",
        LayerSource::Adjust {
            step: StepRecord::new(StepKind::Operation {
                operation: "Curves".to_string(),
                accepts: crate::image_steps::Accepts::Display,
                settings: serde_json::json!({ "amount": 0.5 }),
            }),
        },
    );
    let id = curves.id;
    document.insert_layer(usize::MAX, curves).unwrap();
    id
}

/// Gives the document the stars a star removal took out of `inputs`.
fn add_stars(document: &mut Document, inputs: &[&str]) {
    for name in inputs {
        let stars = StepRecord::new(StepKind::Operation {
            operation: flow_operations::CHANNEL_STACK.to_string(),
            accepts: crate::image_steps::Accepts::Linear,
            settings: serde_json::json!({}),
        })
        .for_band(&format!("{name}@stars"));
        document
            .insert_step(StageKind::Sources, usize::MAX, stars)
            .unwrap();
    }
}

fn texts(changes: &[RecipeChange]) -> Vec<&str> {
    changes.iter().map(|change| change.text.as_str()).collect()
}

/// A picture is offered the partial recipes its inputs fill and its parts
/// can take, and each says whether the picture has it already.
/// One command chooses a recipe or a partial recipe by name, so no name
/// may be both.
#[test]
fn no_partial_recipe_has_the_name_of_a_recipe() {
    let mut names: Vec<&str> = RECIPES
        .iter()
        .map(|recipe| recipe.name)
        .chain(PARTIAL_RECIPES.iter().map(|recipe| recipe.name))
        .collect();
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count);
}

#[test]
fn the_partial_recipes_offered_fit_the_picture() {
    let lrgb = ["luminance", "red", "green", "blue"];
    assert_eq!(
        offered(&document(&lrgb, "LRGB"), &lrgb),
        [
            ("Super luminance", false),
            ("Luminance", true),
            ("RGB stars", false),
            ("Stars on a layer of their own", false),
            ("Masked stretch with a Curves layer", false),
            ("Second stretch for a bright core", false),
        ]
    );

    let rgb = ["red", "green", "blue"];
    assert_eq!(
        offered(&document(&rgb, "RGB"), &rgb),
        [
            ("Synthetic luminance from RGB", false),
            ("RGB stars", false),
            ("Stars on a layer of their own", false),
            ("Masked stretch with a Curves layer", false),
        ]
    );

    // A narrowband picture takes its luminance from its lines, and has no
    // color for lines to go over or stretches for a Masked recipe.
    let lines = ["ha", "oiii", "sii"];
    assert_eq!(
        offered(&document(&lines, "Narrowband"), &lines),
        [
            ("Synthetic luminance", false),
            ("Hydrogen as luminance", false),
            ("Stars from Ha and OIII", false),
            ("Stars on a layer of their own", false),
        ]
    );

    // Color with lines: the lines go over the color.
    let both = ["red", "green", "blue", "ha"];
    let with_lines = offered(&document(&both, "RGB"), &both);
    assert!(with_lines.contains(&("Emission lines", false)));
    assert!(offered(&document(&both, "RGB with emission lines"), &both)
        .contains(&("Emission lines", true)));

    // Every name is used once, and none is a recipe's name.
    for (at, recipe) in PARTIAL_RECIPES.iter().enumerate() {
        assert!(PARTIAL_RECIPES[..at]
            .iter()
            .all(|other| other.name != recipe.name));
        assert!(RECIPES.iter().all(|other| other.name != recipe.name));
    }
}

/// A super luminance takes the place of the luminance stack in the part
/// the picture has: the part keeps its place, opacity and steps, and the
/// sum starts with the luminance stack's stretch.
#[test]
fn a_super_luminance_takes_the_luminance_s_place_and_its_stretch() {
    let channels = ["luminance", "red", "green", "blue"];
    let inputs = names(&channels);
    let mut document = lrgb_with_stars(&channels);
    assert_eq!(part_names(&document), ["Color", "Luminance", "RGB stars"]);
    let curves = add_curves(&mut document);

    // What a person set: the luminance's stretch, the part's opacity and a
    // step of the part's own.
    let (stretch, mut settings) = first_stretch(&document, "luminance");
    settings["model"] = starting_stretch("masked");
    settings["model"]["target_background"] = serde_json::json!(0.17);
    document.set_step_settings(stretch, settings.clone());
    let part = document.parts()[1].id;
    document.layer_mut(part).unwrap().opacity = 0.8;
    document
        .insert_layer_step(
            part,
            StepRecord::new(StepKind::Operation {
                operation: "Curves".to_string(),
                accepts: crate::image_steps::Accepts::Display,
                settings: serde_json::json!({ "amount": 0.3 }),
            }),
        )
        .unwrap();
    let layers = document.layers().len();

    let recipe = partial("Super luminance");
    let planned = document.partial_recipe_changes(recipe, &inputs);
    let before = document.to_json();
    let changes = document.use_partial_recipe(recipe, &inputs);
    assert_eq!(changes, planned);
    assert_ne!(document.to_json(), before);
    assert_eq!(
        texts(&changes),
        [
            "Adds the input Super luminance, with a Weighted sum step and a Stretch step. The input is made right after the change, and the part that shows it is empty until then.",
            "The Stretch step of Super luminance starts with the settings of the Stretch step of L.",
            "The part Luminance shows Super luminance in place of L. The part is renamed Super luminance. Its place, mask and steps stay.",
            "L stays an input with its steps. No layer shows it by itself.",
        ]
    );
    assert_eq!(
        changes
            .iter()
            .map(|change| change.replaces)
            .collect::<Vec<_>>(),
        [false, false, true, false]
    );

    // The same part, where it was, with what the person set.
    assert_eq!(document.layers().len(), layers);
    assert_eq!(
        parts(&document)[1],
        ("Super luminance".to_string(), names(&["luminance@sum"]))
    );
    assert_eq!(
        part_names(&document),
        ["Color", "Super luminance", "RGB stars"]
    );
    let group = document.parts()[1];
    assert_eq!(group.id, part);
    assert_eq!(group.opacity, 0.8);
    assert_eq!(group.steps.len(), 1);
    assert_eq!(document.layers().last().unwrap().id, curves);
    let shown = document.group_members(part).next().unwrap();
    assert_eq!(
        shown.name,
        document.input_layer_name("luminance@sum", [1.0; 3], shown.blend)
    );
    // The sum's stretch is the luminance's, which keeps its own.
    assert_eq!(first_stretch(&document, "luminance@sum").1, settings);
    assert_eq!(first_stretch(&document, "luminance").1, settings);

    // The picture has it now, and a second use changes nothing.
    assert!(document.has_partial_recipe(recipe, &inputs));
    let again = document.to_json();
    assert!(document.use_partial_recipe(recipe, &inputs).is_empty());
    assert_eq!(document.to_json(), again);

    // Back to the luminance stack by itself: the sum goes with its steps.
    let back = document.use_partial_recipe(partial("Luminance"), &inputs);
    assert_eq!(
        texts(&back),
        [
            "The part Super luminance shows L in place of Super luminance. The part is renamed Luminance. Its place, mask and steps stay.",
            "Removes the input Super luminance and its steps, because no layer shows it.",
        ]
    );
    assert!(back.iter().all(|change| change.replaces));
    assert_eq!(
        parts(&document)[1],
        ("Luminance".to_string(), names(&["luminance"]))
    );
    assert!(!document.channels().contains(&"luminance@sum".to_string()));
    assert!(document
        .stages()
        .iter()
        .flat_map(|stage| stage.steps.iter())
        .all(|step| step.band.as_deref() != Some("luminance@sum")));
    assert_eq!(document.parts()[1].opacity, 0.8);
}

/// A part a person named keeps its name, and a sum a mask reads stays.
#[test]
fn a_part_a_person_named_keeps_its_name_and_a_sum_in_use_stays() {
    let channels = ["luminance", "red", "green", "blue"];
    let inputs = names(&channels);
    let mut document = document(&channels, "LRGB with a super luminance");
    let part = document.parts()[1].id;
    document.layer_mut(part).unwrap().name = "Detail".to_string();
    document.add_mask(SharedMask::new(names(&["luminance@sum"])));

    let changes = document.use_partial_recipe(partial("Luminance"), &inputs);
    assert_eq!(
        texts(&changes),
        ["The part Detail shows L in place of Super luminance. Its place, mask and steps stay."]
    );
    assert_eq!(
        parts(&document)[1],
        ("Detail".to_string(), names(&["luminance"]))
    );
    assert!(first_stretch(&document, "luminance@sum").1.is_object());
}

/// A picture with no luminance part gets one above its color and beneath
/// its stars; the adjustment layers on top stay on top.
#[test]
fn a_luminance_goes_above_the_color_and_beneath_the_stars() {
    let channels = ["red", "green", "blue"];
    let inputs = names(&channels);
    let mut document = document(&channels, "RGB with RGB stars");
    let curves = add_curves(&mut document);
    assert_eq!(part_names(&document), ["Color", "RGB stars"]);

    let recipe = partial("Synthetic luminance from RGB");
    let planned = document.partial_recipe_changes(recipe, &inputs);
    let changes = document.use_partial_recipe(recipe, &inputs);
    assert_eq!(changes, planned);
    assert_eq!(
        texts(&changes),
        [
            "Adds the input Synthetic luminance from RGB, with a Weighted sum step and a Stretch step. The input is made right after the change, and the part that shows it is empty until then.",
            "Adds the part Synthetic luminance from RGB above the part Color. It sets the lightness of the layers beneath it.",
        ]
    );
    assert!(changes.iter().all(|change| !change.replaces));
    assert_eq!(
        part_names(&document),
        ["Color", "Synthetic luminance from RGB", "RGB stars"]
    );
    assert_eq!(document.parts()[1].blend, BlendMode::Luminance);
    assert_eq!(document.layers().last().unwrap().id, curves);
    assert!(document.has_partial_recipe(recipe, &inputs));

    // A narrowband picture's luminance from its lines starts at the
    // opacity that part starts with, and changing to hydrogen alone keeps
    // it.
    let lines = ["ha", "oiii", "sii"];
    let line_inputs = names(&lines);
    let mut nebula = self::document(&lines, "Narrowband");
    nebula.use_partial_recipe(partial("Synthetic luminance"), &line_inputs);
    assert_eq!(part_names(&nebula), ["Nebula", "Synthetic luminance"]);
    assert_eq!(nebula.parts()[1].opacity, 0.7);
    let changes = nebula.use_partial_recipe(partial("Hydrogen as luminance"), &line_inputs);
    assert_eq!(
        texts(&changes),
        [
            "The part Synthetic luminance shows Ha in place of Synthetic luminance. The part is renamed Luminance from Ha. Its place, mask and steps stay.",
            "Removes the input Synthetic luminance and its steps, because no layer shows it.",
        ]
    );
    assert_eq!(
        parts(&nebula)[1],
        ("Luminance from Ha".to_string(), names(&["ha"]))
    );
    assert_eq!(nebula.parts()[1].opacity, 0.7);
}

/// The stars of red, green and blue take the place of a narrowband
/// picture's own stars: the old part goes with its layers, and the new
/// part goes over the other parts, beneath the adjustment layers.
#[test]
fn rgb_stars_take_the_place_of_a_narrowband_picture_s_own_stars() {
    let channels = ["ha", "oiii", "red", "green", "blue"];
    let inputs = names(&channels);
    let mut document = document(&channels, "Narrowband with stars colored from Ha and OIII");
    let curves = add_curves(&mut document);
    assert_eq!(part_names(&document), ["Nebula", "Stars from Ha and OIII"]);
    let star_stretches = |document: &Document| -> Vec<String> {
        document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .filter(|step| step.kind.name() == flow_operations::STAR_STRETCH)
            .filter_map(|step| step.band.clone())
            .collect()
    };
    assert_eq!(star_stretches(&document), ["lines@stars"]);

    let recipe = partial("RGB stars");
    let planned = document.partial_recipe_changes(recipe, &inputs);
    let changes = document.use_partial_recipe(recipe, &inputs);
    assert_eq!(changes, planned);
    assert_eq!(
        texts(&changes),
        [
            "Removes the part Stars from Ha and OIII with its layers.",
            "Adds the part RGB stars above the part Nebula. It shows the stars of R, G and B.",
            "Removes the Star stretch step for the stars of Ha and OIII, because no layer shows those stars.",
            "The stars have a Star stretch step of their own, which stretches them together so they keep their colors.",
            "The part is empty until a star removal tool has taken the stars out of R, G and B.",
        ]
    );
    assert_eq!(
        changes
            .iter()
            .map(|change| change.replaces)
            .collect::<Vec<_>>(),
        [true, false, true, false, false]
    );
    assert_eq!(
        parts(&document),
        [
            ("Nebula".to_string(), names(&["oiii", "ha"])),
            (
                "RGB stars".to_string(),
                names(&["blue@stars", "green@stars", "red@stars"])
            ),
        ]
    );
    assert_eq!(star_stretches(&document), ["rgb@stars"]);
    assert_eq!(document.layers().last().unwrap().id, curves);
    assert!(document.has_partial_recipe(recipe, &inputs));
    assert!(document.use_partial_recipe(recipe, &inputs).is_empty());

    // A picture whose stars are inputs already is not told to wait for a
    // tool.
    let mut ready = self::document(&channels, "Narrowband");
    add_stars(&mut ready, &["red", "green", "blue"]);
    let changes = ready.use_partial_recipe(recipe, &inputs);
    assert_eq!(
        texts(&changes),
        [
            "Adds the part RGB stars above the part Nebula. It shows the stars of R, G and B.",
            "The stars have a Star stretch step of their own, which stretches them together so they keep their colors.",
        ]
    );
}

/// Emission lines go over the color and beneath the luminance, which sets
/// the lightness of the lines too.
#[test]
fn emission_lines_go_beneath_the_luminance() {
    let channels = ["luminance", "red", "green", "blue", "ha", "oiii"];
    let inputs = names(&channels);
    let mut document = lrgb_with_stars(&channels);
    let recipe = partial("Emission lines");
    let planned = document.partial_recipe_changes(recipe, &inputs);
    let changes = document.use_partial_recipe(recipe, &inputs);
    assert_eq!(changes, planned);
    assert_eq!(
        texts(&changes),
        ["Adds the part Emission lines beneath the part Luminance, at 50% opacity. It adds Ha and OIII over the color, each in its own color."]
    );
    assert_eq!(
        part_names(&document),
        ["Color", "Emission lines", "Luminance", "RGB stars"]
    );
    assert!(document.has_partial_recipe(recipe, &inputs));

    // With no luminance, above the color and beneath the stars.
    let rgb = ["red", "green", "blue", "ha"];
    let mut color = self::document(&rgb, "RGB with RGB stars");
    let changes = color.use_partial_recipe(recipe, &names(&rgb));
    assert_eq!(
        texts(&changes),
        ["Adds the part Emission lines above the part Color, at 50% opacity. It adds Ha over the color, each in its own color."]
    );
    assert_eq!(part_names(&color), ["Color", "Emission lines", "RGB stars"]);
}

/// The Masked stretch changes the first stretches, the super luminance's
/// with them, and adds one Curves layer; the parts stay as they are.
#[test]
fn a_masked_stretch_changes_the_stretches_and_keeps_the_parts() {
    let channels = ["luminance", "red", "green", "blue"];
    let inputs = names(&channels);
    let mut document = document(&channels, "LRGB with a super luminance");
    let before = parts(&document);
    let recipe = partial("Masked stretch with a Curves layer");
    assert!(!document.has_partial_recipe(recipe, &inputs));

    let planned = document.partial_recipe_changes(recipe, &inputs);
    let changes = document.use_partial_recipe(recipe, &inputs);
    assert_eq!(changes, planned);
    assert_eq!(
        texts(&changes),
        [
            "Replaces the first Stretch step of L, R, G, B and Super luminance with a Masked stretch at a Background of 0.20. The settings those steps had are not kept.",
            "Adds a Curves layer on top of the picture, which darkens the sky and adds contrast.",
        ]
    );
    assert!(changes[0].replaces && !changes[1].replaces);
    assert_eq!(parts(&document), before);
    let masked: Vec<String> = stretch_kinds(&document)
        .into_iter()
        .filter(|(_, kind)| kind == "masked")
        .map(|(input, _)| input)
        .collect();
    assert_eq!(
        masked,
        ["luminance", "red", "green", "blue", "luminance@sum"]
    );
    let top = document.layers().last().unwrap();
    assert!(matches!(&top.source, LayerSource::Adjust { step } if step.kind.name() == "Curves"));
    assert!(document.has_partial_recipe(recipe, &inputs));
    assert!(document.use_partial_recipe(recipe, &inputs).is_empty());

    // A picture that has a Curves layer and one stretch left to change.
    let (stretch, mut settings) = first_stretch(&document, "red");
    settings["model"] = starting_stretch(starting_stretch_kind());
    document.set_step_settings(stretch, settings);
    let changes = document.use_partial_recipe(recipe, &inputs);
    assert_eq!(
        texts(&changes),
        ["Replaces the first Stretch step of R with a Masked stretch at a Background of 0.20. The settings that step had are not kept."]
    );
}

/// The stars in color of a picture lose their purple and magenta, in a
/// step of their part; stars in white have none to lose.
#[test]
fn color_fringes_are_mixed_out_of_the_stars() {
    let rgb = ["red", "green", "blue"];
    let inputs = names(&rgb);
    let recipe = partial("Less color fringing on stars");
    let mut picture = document(&rgb, "RGB with RGB stars");
    let changes = picture.use_partial_recipe(recipe, &inputs);
    assert_eq!(changes.len(), 1);
    assert!(!changes[0].replaces);
    let part = picture
        .layers()
        .iter()
        .find(|layer| {
            layer
                .steps
                .iter()
                .any(|step| step.kind.name() == "Color mixer")
        })
        .unwrap();
    assert!(changes[0].text.contains(&part.name), "{changes:?}");
    let Some(step) = part
        .steps
        .iter()
        .find(|step| step.kind.name() == "Color mixer")
    else {
        panic!("the part has a Color mixer");
    };
    let StepKind::Operation { settings, .. } = &step.kind else {
        panic!("a Color mixer has settings");
    };
    let started = starting_settings(step_operations::COLOR_MIXER);
    for (control, saturation) in [
        ("purple_saturation", -0.8),
        ("magenta_saturation", -0.8),
        ("red_saturation", 0.0),
    ] {
        assert!(started[control].is_number(), "{control}");
        assert_eq!(settings[control], saturation, "{control}");
    }

    let lines = ["ha", "oiii", "sii"];
    let white = document(&lines, "Narrowband with its own stars");
    assert!(!offered(&white, &lines)
        .iter()
        .any(|(name, _)| *name == recipe.name));
}

/// For every partial recipe a picture can take, the changes read before
/// are the changes made, reading them changes nothing, and the picture
/// then has what the partial recipe makes.
#[test]
fn the_changes_a_person_reads_are_the_changes_made() {
    let pictures: [(&[&str], &str); 6] = [
        (&["luminance", "red", "green", "blue"], "LRGB"),
        (
            &["luminance", "red", "green", "blue", "ha"],
            "LRGB with emission lines",
        ),
        (&["red", "green", "blue"], "RGB with RGB stars"),
        (&["ha", "oiii", "sii"], "Narrowband with its own stars"),
        (
            &["ha", "oiii", "sii", "red", "green", "blue"],
            "Narrowband with RGB stars",
        ),
        (
            &["ha", "oiii", "red", "green", "blue"],
            "RGB with a narrowband core",
        ),
    ];
    let mut tried = 0;
    for (channels, recipe) in pictures {
        let inputs = names(channels);
        let picture = document(channels, recipe);
        for partial in picture.partial_recipes_for(&inputs) {
            let before = picture.to_json();
            let planned = picture.partial_recipe_changes(partial, &inputs);
            assert_eq!(picture.to_json(), before, "{recipe}: {}", partial.name);
            assert_eq!(
                planned.is_empty(),
                picture.has_partial_recipe(partial, &inputs),
                "{recipe}: {}",
                partial.name
            );
            let mut changed = picture.clone();
            let layers = changed.layers().len();
            let made = changed.use_partial_recipe(partial, &inputs);
            assert_eq!(made, planned, "{recipe}: {}", partial.name);
            if made.is_empty() {
                assert_eq!(changed.to_json(), before);
                continue;
            }
            tried += 1;
            assert!(
                changed.has_partial_recipe(partial, &inputs),
                "{recipe}: {}",
                partial.name
            );
            assert!(changed.use_partial_recipe(partial, &inputs).is_empty());
            // The document is still one the app opens, with its groups
            // whole.
            let read = Document::from_json(&changed.to_json()).unwrap();
            assert_eq!(read.layers().len(), changed.layers().len());
            // No layer of a part the partial recipe does not name is lost:
            // a part of stars is replaced only by a part of stars.
            if !matches!(partial.change, PartialChange::Stars(_)) {
                assert!(
                    changed.layers().len() >= layers,
                    "{recipe}: {}",
                    partial.name
                );
            }
        }
    }
    assert!(tried >= 20, "{tried}");
}

/// How the view of the whole picture stretches the channel `layer` shows,
/// and whether it shows the channel before its stretch.
fn planned_stretch(document: &Document, layer: Uuid) -> (PlannedStretch, bool) {
    planned_stretch_in(document, layer, &Place::Final.view())
}

fn planned_stretch_in(document: &Document, layer: Uuid, view: &View) -> (PlannedStretch, bool) {
    let plan = plan(document, view);
    plan.stack
        .iter()
        .find_map(|entry| match entry {
            StackEntry::Band {
                layer: shown,
                channel,
                ..
            } if *shown == layer => Some((
                plan.channels[*channel].stretch.clone(),
                plan.channels[*channel].before_stretch,
            )),
            _ => None,
        })
        .unwrap()
}

/// A second stretch for a bright core adds one layer and one mask to the
/// luminance part. The layer shows luminance before its Stretch steps,
/// behind the mask, and no stretch the picture had changes.
#[test]
fn a_second_stretch_for_a_bright_core_is_a_layer_behind_a_mask() {
    let lrgb = ["luminance", "red", "green", "blue"];
    let inputs = names(&lrgb);
    let before = document(&lrgb, "LRGB");
    let core = partial("Second stretch for a bright core");
    let mut picture = before.clone();
    let made = picture.use_partial_recipe(core, &inputs);
    assert_eq!(made.len(), 3, "{made:?}");
    assert!(made.iter().all(|change| !change.replaces));
    assert!(texts(&made)[0].starts_with(
        "Adds the layer L, bright core to the part Luminance, over the layer L as gray."
    ));
    assert!(texts(&made)[1].starts_with("Adds the mask Bright core of L."));

    // One layer more, in the luminance part, right above the layer it
    // covers.
    assert_eq!(picture.layers().len(), before.layers().len() + 1);
    assert_eq!(
        parts(&picture).last().unwrap(),
        &(
            "Luminance".to_string(),
            vec!["luminance".to_string(), "luminance".to_string()]
        )
    );
    let second = picture.second_stretches();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].background, Some(SECOND_STRETCH_BACKGROUND));
    assert!(second[0].masked);
    let layer = picture
        .layers()
        .iter()
        .find(|layer| layer.id == second[0].layer)
        .unwrap()
        .clone();
    let (part, first, _) = picture.luminance_part().unwrap();
    assert_eq!(layer.group, Some(part));
    let place = |id: Uuid| picture.layers().iter().position(|layer| layer.id == id);
    assert_eq!(place(layer.id), place(first).map(|at| at + 1));
    let Some(MaskRecord::Shared { mask, inverted }) = layer.mask else {
        panic!("the layer has no shared mask");
    };
    let mask = picture.mask(mask).unwrap();
    assert!(!inverted);
    assert_eq!(mask.inputs, ["luminance"]);
    assert_eq!((mask.shape, mask.reach), (MaskShape::Value, 3.0));

    // The stretches the picture had are as they were, and the new layer
    // is drawn without luminance's.
    assert_eq!(
        serde_json::to_value(picture.stage(StageKind::Stretch)).unwrap(),
        serde_json::to_value(before.stage(StageKind::Stretch)).unwrap()
    );
    assert!(matches!(
        planned_stretch(&picture, first),
        (PlannedStretch::Document(_), false)
    ));
    assert_eq!(
        planned_stretch(&picture, layer.id),
        (PlannedStretch::Linear, true)
    );
    // The view the layer's stretch is worked out from ends before that
    // stretch, and shows luminance before every stretch too.
    let sampled = View {
        subject: Subject::Layer(layer.id),
        up_to: UpTo::EndOf(StageKind::Combine),
        stretch: DisplayStretch::Document,
        own_until: Some(OwnUntil {
            layer: layer.id,
            after: None,
        }),
    };
    assert_eq!(
        planned_stretch_in(&picture, layer.id, &sampled),
        (PlannedStretch::Preview, true)
    );
    assert_eq!(
        layer_words(&picture, &layer),
        "normal · 100% · before the input's stretch · where Bright core of L is strong"
    );

    // The picture still has its luminance, and now the second stretch.
    let now = offered(&picture, &lrgb);
    assert!(now.contains(&("Luminance", true)));
    assert!(now.contains(&("Second stretch for a bright core", true)));
    assert!(picture.use_partial_recipe(core, &inputs).is_empty());

    // Match at the edge sets the Background within the slider's range.
    assert!(picture.set_second_stretch_background(layer.id, 0.9));
    assert_eq!(
        picture.second_stretch(layer.id).unwrap().background,
        Some(SECOND_STRETCH_BACKGROUNDS.1)
    );
    assert!(!picture.set_second_stretch_background(first, 0.2));

    // With its own stretch off the layer shows luminance after its
    // Stretch steps, as any layer does, and has no second stretch.
    let mut off = picture.clone();
    assert!(off.set_step_enabled(second[0].step, false));
    assert_eq!(off.second_stretch(layer.id), None);
    assert!(matches!(
        planned_stretch(&off, layer.id),
        (PlannedStretch::Document(_), false)
    ));
    // And the choice is not offered to a layer with no stretch of its own.
    assert!(!off.offers_before_stretch(layer.id));
    assert!(!off.set_before_stretch(first, true));
    assert!(off.set_before_stretch(layer.id, false));

    // A super luminance afterwards takes the second stretch with it.
    let moved = picture.use_partial_recipe(partial("Super luminance"), &inputs);
    assert!(
        texts(&moved)
            .iter()
            .any(|text| text.starts_with(
                "The layer Super luminance, bright core and its mask show Super luminance in place of L."
            )),
        "{moved:?}"
    );
    let sum = PartKind::SuperLuminance.sum().unwrap();
    let layer = picture
        .layers()
        .iter()
        .find(|known| known.id == layer.id)
        .unwrap();
    assert_eq!(layer.source, LayerSource::Band { band: sum.clone() });
    assert_eq!(layer.name, "Super luminance, bright core");
    let Some(MaskRecord::Shared { mask, .. }) = layer.mask else {
        panic!("the layer has no shared mask");
    };
    let mask = picture.mask(mask).unwrap();
    assert_eq!(mask.inputs, [sum]);
    assert_eq!(mask.name, "Bright core of Super luminance");
    assert!(offered(&picture, &lrgb).contains(&("Second stretch for a bright core", true)));
}

/// A group with an Output stretch of its own shows every input in it
/// before the input's Stretch steps, when it is set to.
#[test]
fn a_group_shows_its_inputs_before_their_stretches() {
    let mut picture = document(&["red", "green", "blue"], "RGB");
    let color = picture
        .layers()
        .iter()
        .find(|layer| layer.source == LayerSource::Group)
        .unwrap()
        .id;
    let shown: Vec<Uuid> = picture
        .layers()
        .iter()
        .filter(|layer| layer.group == Some(color))
        .map(|layer| layer.id)
        .collect();
    assert_eq!(shown.len(), 3);
    // With no stretch of its own the group is not offered the choice.
    assert!(!picture.set_before_stretch(color, true));
    let mut masked = starting_stretch("masked");
    masked["target_background"] = 0.2.into();
    picture
        .insert_layer_step(
            color,
            StepRecord::new(StepKind::Operation {
                operation: flow_operations::OUTPUT_STRETCH.to_string(),
                accepts: crate::image_steps::Accepts::Display,
                settings: filled_settings(
                    flow_operations::OUTPUT_STRETCH,
                    &serde_json::json!({ "model": masked }),
                ),
            }),
        )
        .unwrap();
    assert!(picture.set_before_stretch(color, true));
    for layer in shown {
        assert_eq!(
            planned_stretch(&picture, layer),
            (PlannedStretch::Linear, true)
        );
    }
}

/// A picture with no luminance part has no place for a second stretch of
/// a bright core.
#[test]
fn a_second_stretch_needs_a_luminance_part() {
    let rgb = ["red", "green", "blue"];
    let mut picture = document(&rgb, "RGB");
    let core = partial("Second stretch for a bright core");
    assert!(!picture.partial_recipe_fits(core, &names(&rgb)));
    assert_eq!(picture.add_core_stretch(), None);
    // A synthetic luminance gives it one.
    assert!(!picture
        .use_partial_recipe(partial("Synthetic luminance from RGB"), &names(&rgb))
        .is_empty());
    assert!(picture.partial_recipe_fits(core, &names(&rgb)));
}
