use serde_json::Value;
use uuid::Uuid;

use super::*;

fn document(channels: &[&str]) -> Document {
    let settings: Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
    document_from_color_setup("Default", &settings, channels).unwrap()
}

fn names(channels: &[&str]) -> Vec<String> {
    channels.iter().map(|channel| channel.to_string()).collect()
}

fn recipe(name: &str) -> &'static Recipe {
    RECIPES.iter().find(|recipe| recipe.name == name).unwrap()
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

#[test]
fn the_recipes_offered_are_those_the_inputs_can_fill() {
    let offered = |channels: &[&str]| -> Vec<&str> {
        recipes_for(&names(channels))
            .into_iter()
            .map(|recipe| recipe.name)
            .collect()
    };
    assert_eq!(
        offered(&["ha", "oiii", "sii"]),
        [
            "Narrowband with its own stars",
            "Narrowband with stars colored from Ha and OIII",
            "Narrowband with hydrogen as luminance",
            "Narrowband with a synthetic luminance",
            "Narrowband",
            "Narrowband with sulfur in gold"
        ]
    );
    // The gold recipes need all three lines.
    assert_eq!(
        offered(&["ha", "oiii"]),
        [
            "Narrowband with its own stars",
            "Narrowband with stars colored from Ha and OIII",
            "Narrowband with hydrogen as luminance",
            "Narrowband with a synthetic luminance",
            "Narrowband"
        ]
    );
    // A synthetic luminance needs hydrogen and one line more.
    assert!(PartKind::LineSumLuminance.fits(&names(&["ha", "sii"])));
    assert!(!PartKind::LineSumLuminance.fits(&names(&["ha"])));
    assert!(!PartKind::LineSumLuminance.fits(&names(&["oiii", "sii"])));
    // Stars colored from the lines need hydrogen and oxygen.
    assert!(PartKind::LineStars.fits(&names(&["ha", "oiii"])));
    assert!(!PartKind::LineStars.fits(&names(&["ha", "sii"])));
    assert_eq!(
        offered(&["red", "green", "blue"]),
        [
            "RGB with RGB stars",
            "RGB with a synthetic luminance",
            "RGB"
        ]
    );
    assert!(
        offered(&["red", "green", "blue", "luminance", "ha"]).contains(&"LRGB with emission lines")
    );
    assert!(offered(&["ha", "oiii", "red", "green", "blue"]).contains(&"Narrowband with RGB stars"));
    assert!(!offered(&["ha", "oiii"]).contains(&"Narrowband with RGB stars"));
    // A narrowband core needs a color picture and a palette's lines.
    assert!(
        offered(&["ha", "oiii", "red", "green", "blue"]).contains(&"RGB with a narrowband core")
    );
    assert!(!offered(&["red", "green", "blue"]).contains(&"RGB with a narrowband core"));
    assert!(!offered(&["ha", "oiii"]).contains(&"RGB with a narrowband core"));
}

#[test]
fn a_recipe_makes_its_parts_and_keeps_adjustment_layers_above_them() {
    let inputs = names(&["ha", "oiii", "red", "green", "blue"]);
    let mut document = document(&["ha", "oiii", "red", "green", "blue"]);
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
    let curves_id = curves.id;
    document.insert_layer(usize::MAX, curves).unwrap();

    assert!(document.use_recipe(recipe("Narrowband with RGB stars"), &inputs));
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
    assert_eq!(document.layers().last().unwrap().id, curves_id);
    let stars = document.parts()[1];
    assert_eq!(stars.blend, BlendMode::Screen);
    assert_eq!(stars.palette.as_ref().unwrap().name, "RGB");
    assert_eq!(document.parts()[0].palette.as_ref().unwrap().name, "HOO");

    // Red, green and blue with their stars apart: the color part beneath
    // and the stars over it, with the Star stretch.
    let rgb = names(&["red", "green", "blue"]);
    let mut color = Document::new("test");
    assert!(color.use_recipe(recipe("RGB with RGB stars"), &rgb));
    let made: Vec<String> = parts(&color).into_iter().map(|(name, _)| name).collect();
    assert_eq!(made.last().map(String::as_str), Some("RGB stars"));
    assert_eq!(made.len(), 2);
    assert!(color
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .any(|step| step.kind.name() == flow_operations::STAR_STRETCH));

    // RGB stars bring the Star stretch step, once, and it is listed for
    // the stars of red, green and blue only.
    let star_stretches = |document: &Document| {
        document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .filter(|step| step.kind.name() == flow_operations::STAR_STRETCH)
            .map(|step| step.id)
            .collect::<Vec<_>>()
    };
    let stretch = star_stretches(&document);
    assert_eq!(stretch.len(), 1);
    let listed = |channel: &str| {
        input_steps(&document, channel)
            .iter()
            .any(|step| step.id == stretch[0])
    };
    assert!(listed("red@stars") && listed("blue@stars"));
    assert!(!listed("red") && !listed("ha") && !listed("ha@stars"));
    let mut again = document.clone();
    assert!(again.use_recipe(recipe("Narrowband with RGB stars"), &inputs));
    assert_eq!(star_stretches(&again).len(), 1);

    // A recipe the inputs cannot fill changes nothing.
    let before = document.clone();
    assert!(!document.use_recipe(recipe("LRGB"), &inputs));
    assert_eq!(document.to_json(), before.to_json());
}

#[test]
fn an_input_joins_a_part_without_the_rest_changing() {
    let inputs = names(&["red", "green", "blue", "luminance", "ha", "nii"]);
    let mut document = document(&["red", "green", "blue", "luminance", "ha", "nii"]);
    assert!(document.use_recipe(recipe("LRGB"), &inputs));
    let color = document.parts()[0].id;
    let before: Vec<LayerRecord> = document.layers().to_vec();

    // Ha goes into the color of an LRGB picture.
    let (hue, saturation, blend) = Document::default_tone("ha");
    let ha = document.add_layer_showing("ha", Some(color), hue, saturation, blend);
    assert_eq!(
        parts(&document),
        [
            ("Color".to_string(), names(&["blue", "green", "red", "ha"])),
            ("Luminance".to_string(), names(&["luminance"])),
        ]
    );
    let added = document
        .layers()
        .iter()
        .find(|layer| layer.id == ha)
        .unwrap();
    assert_eq!((added.blend, added.group), (BlendMode::Screen, Some(color)));
    // Every other layer is as it was.
    let rest: Vec<&LayerRecord> = document
        .layers()
        .iter()
        .filter(|layer| layer.id != ha)
        .collect();
    assert_eq!(rest, before.iter().collect::<Vec<_>>());
    // The part still follows its palette, and the added layer stays when a
    // slot is given another input.
    assert!(document.set_palette_input_in(Some(color), "red", "nii"));
    assert_eq!(
        parts(&document)[0].1,
        names(&["blue", "green", "nii", "ha"])
    );

    // An input can also go on top of everything, in no part.
    let nii = document.add_layer_showing("nii", None, 12.0, 1.0, BlendMode::Screen);
    assert_eq!(document.layers().last().unwrap().id, nii);

    let routes = document.routes();
    let of = |input: &str| -> Vec<Option<Uuid>> {
        routes
            .iter()
            .filter(|route| route.input == input)
            .map(|route| route.part)
            .collect()
    };
    assert_eq!(of("ha"), [Some(color)]);
    assert_eq!(of("nii"), [Some(color), None]);
    assert!(of("red").is_empty());
    let slot = routes.iter().find(|route| route.shows == "nii").unwrap();
    assert_eq!(slot.slot.as_deref(), Some("red"));
}

#[test]
fn two_parts_keep_a_palette_and_masks_each() {
    let inputs = names(&["ha", "oiii", "sii"]);
    let mut document = document(&["ha", "oiii", "sii"]);
    assert!(document.use_recipe(recipe("Narrowband"), &inputs));
    let first = document.parts()[0].id;
    let second = document.add_part(PartKind::Nebula, &inputs).unwrap();
    let foraxx = PALETTES
        .iter()
        .find(|palette| palette.name == "SHO, Foraxx")
        .unwrap();
    document.apply_palette_in(Some(first), foraxx, &Default::default());
    document.apply_palette_in(Some(second), foraxx, &Default::default());
    assert_eq!(document.masks().len(), 4);
    assert!(document.set_palette_input_in(Some(second), "oiii", "sii"));
    let reads = |part: Uuid| -> Vec<Vec<String>> {
        document
            .masks()
            .iter()
            .filter(|mask| mask.part == Some(part))
            .map(|mask| mask.inputs.clone())
            .collect()
    };
    assert_eq!(reads(first), [names(&["oiii"]), names(&["ha", "oiii"])]);
    assert_eq!(reads(second), [names(&["sii"]), names(&["ha", "sii"])]);
    assert!(document.uses_palette_in(Some(first), foraxx));
    assert_eq!(parts(&document).len(), 2);

    // The document survives a round trip with its parts' palettes.
    let again = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(again.to_json(), document.to_json());
}

#[test]
fn every_kind_of_part_is_made_from_inputs_that_fit_it() {
    let inputs = names(&["red", "green", "blue", "luminance", "ha", "oiii"]);
    for kind in PartKind::ALL {
        let mut document = document(&["red", "green", "blue", "luminance", "ha", "oiii"]);
        if kind == PartKind::Comet {
            // The comet part needs a set of stacks made on a comet: see
            // `a_comet_picture_shows_the_comet_under_the_stars_of_the_first_set`.
            assert!(document.add_part(kind, &inputs).is_none());
            continue;
        }
        if kind == PartKind::ColorSumLuminance {
            // The sum of the colors is for a picture with no luminance
            // stack: see `a_super_luminance_adds_the_input_it_shows`.
            assert!(document.add_part(kind, &inputs).is_none());
            continue;
        }
        let layers = document.layers().len();
        let part = document.add_part(kind, &inputs).unwrap();
        assert_eq!(document.layers().last().unwrap().id, part, "{kind:?}");
        let members = document.group_members(part).count();
        assert_eq!(document.layers().len(), layers + members + 1);
        assert_eq!(members == 0, kind == PartKind::Empty, "{kind:?}");
    }
    let mut narrow = document(&["ha"]);
    assert!(narrow.add_part(PartKind::Color, &names(&["ha"])).is_none());
    assert!(narrow
        .add_part(PartKind::Luminance, &names(&["ha"]))
        .is_none());
}

#[test]
fn a_palette_keeps_each_layer_by_its_slot_however_they_are_ordered() {
    let inputs = names(&["ha", "oiii", "sii", "nii"]);
    let mut document = document(&["ha", "oiii", "sii", "nii"]);
    assert!(document.use_recipe(recipe("Narrowband"), &inputs));
    let part = document.parts()[0].id;
    let layer_of = |document: &Document, slot: &str| -> LayerRecord {
        document
            .group_members(part)
            .find(|layer| layer.slot.as_deref() == Some(slot))
            .unwrap()
            .clone()
    };
    // A person reorders the part's layers and changes one's opacity.
    let ha = layer_of(&document, "ha");
    let first = document
        .layers()
        .iter()
        .position(|layer| layer.group == Some(part))
        .unwrap();
    document.place_layer(ha.id, first, Some(part));
    document.layer_mut(ha.id).unwrap().opacity = 0.4;
    let colors = ["ha", "oiii", "sii"].map(|slot| layer_of(&document, slot).color);

    // Giving another slot a new input keeps every layer's color and the
    // opacity, each with the slot it had.
    assert!(document.set_palette_input_in(Some(part), "oiii", "nii"));
    assert_eq!(
        ["ha", "oiii", "sii"].map(|slot| layer_of(&document, slot).color),
        colors
    );
    assert_eq!(layer_of(&document, "ha").opacity, 0.4);
    assert!(matches!(
        &layer_of(&document, "oiii").source,
        LayerSource::Band { band } if band == "nii"
    ));
}

#[test]
fn a_layer_that_leaves_its_part_is_not_replaced_by_another_palette() {
    let inputs = names(&["red", "green", "blue", "ha", "oiii"]);
    let mut document = document(&["red", "green", "blue", "ha", "oiii"]);
    assert!(document.use_recipe(recipe("RGB"), &inputs));
    let color = document.parts()[0].id;
    let nebula = document.add_part(PartKind::Nebula, &inputs).unwrap();
    let ha = document
        .group_members(nebula)
        .find(|layer| layer.slot.as_deref() == Some("ha"))
        .unwrap()
        .id;
    // Ha moves into the Color part, on top of its layers.
    let top = document
        .layers()
        .iter()
        .position(|layer| layer.id == color)
        .unwrap();
    assert!(document.place_layer(ha, top, Some(color)));
    assert!(document
        .layers()
        .iter()
        .any(|layer| layer.id == ha && layer.slot.is_none()));
    let red_color = document
        .group_members(color)
        .find(|layer| layer.slot.as_deref() == Some("red"))
        .unwrap()
        .color;

    // The Color part's palette changes an input: Ha stays, and red keeps
    // its color.
    assert!(document.set_palette_input_in(Some(color), "blue", "oiii"));
    assert!(document.layers().iter().any(|layer| layer.id == ha));
    assert_eq!(
        document
            .group_members(color)
            .find(|layer| layer.slot.as_deref() == Some("red"))
            .unwrap()
            .color,
        red_color
    );

    // Ungrouping leaves the layers no palette's.
    assert!(document.ungroup(color));
    assert!(document
        .layers()
        .iter()
        .filter(|layer| layer.group.is_none())
        .all(|layer| layer.slot.is_none()));

    // A recipe without RGB stars has no Star stretch step.
    let mut stars = document.clone();
    stars.add_star_stretch("rgb@stars");
    assert!(stars.use_recipe(recipe("RGB"), &inputs));
    assert!(stars
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .all(|step| step.kind.name() != flow_operations::STAR_STRETCH));
}

#[test]
fn edits_keep_groups_whole_and_masks_with_what_uses_them() {
    let inputs = names(&["ha", "oiii", "sii"]);
    let mut document = document(&["ha", "oiii", "sii"]);
    assert!(document.use_recipe(recipe("Narrowband"), &inputs));
    let part = document.parts()[0].id;
    let member = document.group_members(part).next().unwrap().id;
    let curves = StepRecord::new(StepKind::Operation {
        operation: "Curves".to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({}),
    });
    let step = curves.id;
    document.insert_layer_step(member, curves).unwrap();

    // A member's adjustment made a layer stays in the member's group, and
    // the group stays one block.
    let made = document.detach_adjustment(step).unwrap();
    let layers = document.layers();
    let group_at = layers.iter().position(|layer| layer.id == part).unwrap();
    let made_at = layers.iter().position(|layer| layer.id == made).unwrap();
    assert_eq!(layers[made_at].group, Some(part));
    assert!(made_at < group_at);
    assert!(layers[made_at..group_at]
        .iter()
        .all(|layer| layer.group == Some(part)));

    // A kept palette layer keeps its place when a slot changes input.
    let ha = document
        .group_members(part)
        .find(|layer| layer.slot.as_deref() == Some("ha"))
        .unwrap()
        .id;
    let top_of_part = group_at - 1;
    document.place_layer(ha, top_of_part + 1, Some(part));
    let before = document.layers().iter().position(|layer| layer.id == ha);
    assert!(document.set_palette_input_in(Some(part), "sii", "oiii"));
    assert_eq!(
        document.layers().iter().position(|layer| layer.id == ha),
        before
    );

    // A shared mask used only by a layer's own step is in use, and removing
    // it clears the step's mask.
    let mask = document.add_mask(SharedMask::new(names(&["ha"])));
    let own = StepRecord::new(StepKind::Operation {
        operation: "Curves".to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({}),
    });
    let own_id = own.id;
    let mut own = own;
    own.mask = Some(MaskRecord::Shared {
        mask,
        inverted: false,
    });
    document.insert_layer_step(ha, own).unwrap();
    assert!(document.mask_in_use(mask));
    document.remove_mask(mask);
    assert!(document.step(own_id).unwrap().1.mask.is_none());

    // Removing the part removes its layers and the masks its palette made.
    let foraxx = PALETTES
        .iter()
        .find(|palette| palette.name == "SHO, Foraxx")
        .unwrap();
    document.apply_palette_in(Some(part), foraxx, &Default::default());
    assert!(!document.masks().is_empty());
    assert!(document.remove_part(part));
    assert!(document.parts().is_empty());
    assert!(document.masks().iter().all(|mask| mask.part != Some(part)));
}

#[test]
fn emission_lines_use_each_line_with_its_continuum_subtracted_when_there_is_one() {
    let inputs = names(&["red", "green", "blue", "ha", "oiii"]);
    let mut document = document(&["red", "green", "blue", "ha", "oiii"]);
    let line = StepRecord::new(StepKind::Operation {
        operation: flow_operations::CHANNEL_STACK.to_string(),
        accepts: crate::image_steps::Accepts::Linear,
        settings: serde_json::json!({}),
    })
    .for_band("ha@line");
    document
        .insert_step(StageKind::Sources, usize::MAX, line)
        .unwrap();
    let part = document.add_part(PartKind::Lines, &inputs).unwrap();
    let shown: Vec<String> = document
        .group_members(part)
        .filter_map(|layer| match &layer.source {
            LayerSource::Band { band } => Some(band.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(shown, names(&["ha@line", "oiii"]));
    assert_eq!(channel_label("ha@line"), "Ha line");
    assert_eq!(
        Document::default_tone("ha@line").0,
        Document::default_tone("ha").0
    );
}

#[test]
fn a_color_recipe_brings_back_the_stars_a_star_removal_took() {
    let inputs = names(&["red", "green", "blue", "ha"]);
    let mut document = document(&["red", "green", "blue", "ha"]);
    // Without the stars of R, G and B, RGB is the color part alone.
    assert!(document.use_recipe(recipe("RGB"), &inputs));
    assert_eq!(parts(&document).len(), 1);
    for name in ["red", "green", "blue"] {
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
    assert!(document.use_recipe(recipe("RGB with emission lines"), &inputs));
    let made: Vec<String> = parts(&document).into_iter().map(|(name, _)| name).collect();
    assert_eq!(made, ["Color", "Emission lines", "RGB stars"]);
    let lines = document
        .parts()
        .into_iter()
        .find(|part| part.name == "Emission lines")
        .unwrap();
    assert_eq!(lines.opacity, 0.5);
}

/// Broadband color with narrowband lines starts as the nebula from the
/// lines with the stars of red, green and blue. Any other inputs start
/// from the palette that uses the most of them.
#[test]
fn color_with_narrowband_lines_starts_as_narrowband_with_rgb_stars() {
    let starts = |channels: &[&str]| starting_recipe(&names(channels)).map(|recipe| recipe.name);
    assert_eq!(starts(&["red", "green", "blue"]), None);
    assert_eq!(starts(&["sii", "ha", "oiii"]), None);
    assert_eq!(starts(&["luminance", "red", "green", "blue"]), None);
    // One line alone fills no palette.
    assert_eq!(starts(&["red", "green", "blue", "ha"]), None);
    let both = Some("Narrowband with RGB stars");
    assert_eq!(starts(&["red", "green", "blue", "sii", "ha", "oiii"]), both);
    // Two lines are enough: a color camera's broadband set with a
    // dual-band set.
    assert_eq!(starts(&["red", "green", "blue", "ha", "oiii"]), both);
    // Luminance beside them is left for a person to add.
    assert_eq!(
        starts(&["luminance", "red", "green", "blue", "sii", "ha", "oiii"]),
        both
    );
}

/// A comet picture shows red, green and blue of the set made on the comet
/// without their stars, with the stars of the first set, made on the
/// stars, over them. Both sets lose their stars to a star removal.
#[test]
fn a_comet_picture_shows_the_comet_under_the_stars_of_the_first_set() {
    let mut document = document(&["red", "green", "blue"]);
    for name in ["red.2", "green.2", "blue.2"] {
        assert!(document.add_numbered_input(name), "{name}");
    }
    let inputs = document.channels();
    // Not yet a comet picture: no comet recipe or part.
    assert!(!document
        .recipes_for(&inputs)
        .iter()
        .any(|recipe| recipe.name == COMET_RECIPE.name));
    assert!(document.add_part(PartKind::Comet, &inputs).is_none());
    let before = document.clone();

    assert!(document.follow_comet(2, true));
    assert_eq!(document.comet_set, Some(2));
    assert_eq!(document.recipes_for(&inputs)[0].name, COMET_RECIPE.name);
    assert_eq!(document.recipe.as_deref(), Some(COMET_RECIPE.name));
    let mut made = parts(&document);
    for (_, shown) in &mut made {
        shown.sort();
    }
    assert_eq!(
        made,
        [
            ("Comet".to_string(), names(&["blue.2", "green.2", "red.2"])),
            (
                "RGB stars".to_string(),
                names(&["blue@stars", "green@stars", "red@stars"])
            ),
        ]
    );
    let removals: Vec<&str> = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .filter(|step| step.kind.name() == flow_operations::STAR_REMOVAL)
        .filter_map(|step| step.band.as_deref())
        .collect();
    assert!(
        removals.contains(&"rgb") && removals.contains(&"rgb.2"),
        "{removals:?}"
    );
    // The same set again changes nothing, and the picture keeps it saved.
    assert!(!document.follow_comet(2, true));
    let read = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(read.comet_set, Some(2));

    // A saved picture learns which set is the comet's and keeps its layers.
    let mut saved = before;
    assert!(saved.follow_comet(2, false));
    assert_eq!(saved.comet_set, Some(2));
    assert_eq!(saved.recipe, None);
    assert!(!parts(&saved).iter().any(|(name, _)| name == "Comet"));
    assert!(saved.use_recipe(&COMET_RECIPE, &inputs));
    assert_eq!(parts(&saved).len(), 2);
}

/// A comet picture made from the recipe.
fn comet_document() -> Document {
    let mut document = document(&["red", "green", "blue"]);
    for name in ["red.2", "green.2", "blue.2"] {
        assert!(document.add_numbered_input(name), "{name}");
    }
    assert!(document.follow_comet(2, true));
    document
}

/// The comet set's first stretches reach to the brightest of the comet's
/// head: a GHS whose white point is at each input's brightest sample and
/// whose symmetry point is at its sky. An input with no brightest above
/// its range's white keeps its stretch.
#[test]
fn a_comet_s_stretches_reach_its_head() {
    let mut picture = comet_document();
    let reach = std::collections::BTreeMap::from([
        ("red.2".to_string(), (143.0, 0.5)),
        ("green.2".to_string(), (120.0, 0.4)),
        ("blue.2".to_string(), (0.9, 0.4)),
    ]);
    let before = picture.clone();
    assert!(picture.stretch_comet_heads(&reach));
    let model = |document: &Document, input: &str| {
        document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .find(|step| {
                step.kind.name() == flow_operations::STRETCH && step.band.as_deref() == Some(input)
            })
            .and_then(|step| match &step.kind {
                StepKind::Operation { settings, .. } => Some(settings["model"].clone()),
                StepKind::Heal { .. } => None,
            })
    };
    // One curve for every channel of the comet: to the brightest head of
    // them all, from their average sky, so the colors keep their balance.
    let red = model(&picture, "red.2").unwrap();
    assert_eq!(red["type"], "ghs");
    assert_eq!(red["white"], 143.0);
    let sky = (0.5 + 0.4 + 0.4) / 3.0;
    assert!((red["symmetry_point"].as_f64().unwrap() - sky / 143.0).abs() < 1e-9);
    assert!(red["protect_highlights"].as_f64().unwrap() >= red["symmetry_point"].as_f64().unwrap());
    assert_eq!(model(&picture, "green.2"), Some(red.clone()));
    assert_eq!(model(&picture, "blue.2"), Some(red));
    // An input with nothing measured keeps its stretch.
    let mut partial = before.clone();
    let red_only = std::collections::BTreeMap::from([("red.2".to_string(), (143.0, 0.5))]);
    assert!(partial.stretch_comet_heads(&red_only));
    assert_eq!(model(&partial, "green.2"), model(&before, "green.2"));
    // The stars' stretches are left as they were.
    assert_eq!(model(&picture, "red"), model(&before, "red"));
    // A picture with no comet has nothing to reach.
    let mut plain = document(&["red", "green", "blue"]);
    assert!(!plain.stretch_comet_heads(&reach));
}

/// The stars over a comet are masked along the paths its nucleus drew
/// across the stacks made on the stars, and around the nucleus: cleared
/// within each radius and easing back over half as far again. A group
/// that has a mask keeps it.
#[test]
fn the_stars_over_a_comet_are_masked_along_its_paths() {
    let mut document = comet_document();
    let marks = crate::stacked_comet::CometMarks {
        nucleus: (300.0, 200.0),
        paths: vec![vec![(280.0, 190.0), (320.0, 210.0)], Vec::new()],
        head_radius: 24.0,
        path_radius: 18.0,
    };
    assert!(document.mask_comet_paths(&marks));
    let stars = document
        .layers()
        .iter()
        .find(|layer| layer.name == "RGB stars")
        .unwrap();
    let Some(super::document::MaskRecord::Painted(mask)) = &stars.mask else {
        panic!("{:?}", stars.mask);
    };
    assert_eq!(mask.gradients.len(), 1);
    assert_eq!(mask.strokes.len(), 2);
    let path = &mask.strokes[0];
    assert_eq!(path.points, vec![[280.0, 190.0], [320.0, 210.0]]);
    assert_eq!(path.radius, 27.0);
    assert!((path.hardness * path.radius - 18.0).abs() < 1e-4);
    assert_eq!(path.mode, StrokeMode::Subtract);
    let head = &mask.strokes[1];
    assert_eq!(head.points, vec![[300.0, 200.0]]);
    assert_eq!(head.radius, 36.0);
    // The comet's own group is not masked.
    assert!(document
        .layers()
        .iter()
        .find(|layer| layer.name == "Comet")
        .is_some_and(|layer| layer.mask.is_none()));
    // A group with a mask keeps it.
    assert!(!document.mask_comet_paths(&marks));
}

/// A comet's stacks read as the comet's: "R comet", where a further set of
/// stacks reads with its number, "R 2". The stars and the line taken out
/// of a stack read with the stack's name, and so do the comet recipe's
/// layers.
#[test]
fn a_comet_s_stacks_are_named_for_the_comet() {
    let picture = comet_document();
    assert_eq!(picture.input_label("red"), "R");
    assert_eq!(picture.input_label("red.2"), "R comet");
    assert_eq!(picture.input_label("red.2@stars"), "R comet stars");
    assert_eq!(
        picture.input_stack_label("red.2@stars"),
        "Stars from R comet"
    );
    assert_eq!(picture.input_stack_label("red.2"), "Stack");
    let names: Vec<&str> = picture
        .layers()
        .iter()
        .filter(|layer| matches!(&layer.source, LayerSource::Band { band } if band == "red.2"))
        .map(|layer| layer.name.as_str())
        .collect();
    assert_eq!(names, ["R comet as red"]);
    // A further set that is no comet's keeps its number.
    let mut sets = document(&["red", "green", "blue"]);
    assert!(sets.add_numbered_input("red.2"));
    assert_eq!(sets.input_label("red.2"), "R 2");
    assert_eq!(channel_label("red.2"), "R 2");
}

/// A person can name a stack: every place that shows the input shows the
/// name, the stars taken out of it read with it, and the layers named for
/// it follow, but a layer a person named keeps its name. An empty name
/// gives back the default. Only the picture's stacks can be named, and
/// the name is saved with the picture.
#[test]
fn a_comet_picture_saved_before_the_comet_names_renames_its_layers() {
    let mut picture = comet_document();
    let layers: Vec<(Uuid, String)> = picture
        .layers()
        .iter()
        .filter_map(|layer| match &layer.source {
            LayerSource::Band { band } if band.ends_with(".2") => Some((layer.id, band.clone())),
            _ => None,
        })
        .collect();
    assert!(!layers.is_empty());
    // The names an earlier build gave the comet's layers, and one a person
    // gave.
    for (id, band) in &layers {
        let layer = picture.layer_mut(*id).unwrap();
        let color = layer.color.unwrap();
        layer.name = super::layer_name(band, color, layer.blend);
    }
    picture.layer_mut(layers[0].0).unwrap().name = "Nucleus".to_string();

    let reopened = Document::from_json(&picture.to_json()).unwrap();
    let name_of = |id: Uuid| {
        reopened
            .layers()
            .iter()
            .find(|layer| layer.id == id)
            .unwrap()
            .name
            .clone()
    };
    assert_eq!(name_of(layers[0].0), "Nucleus");
    for (id, band) in &layers[1..] {
        let name = name_of(*id);
        assert!(
            name.starts_with(&reopened.input_label(band)),
            "{band}: {name}"
        );
        assert!(name.contains("comet"), "{band}: {name}");
    }
}

#[test]
fn a_stack_can_be_named() {
    let mut picture = comet_document();
    let layer_of = |document: &Document, band: &str| {
        document
            .layers()
            .iter()
            .find(
                |layer| matches!(&layer.source, LayerSource::Band { band: shown } if shown == band),
            )
            .map(|layer| (layer.id, layer.name.clone()))
            .unwrap()
    };
    let (green, _) = layer_of(&picture, "green.2");
    picture.layer_mut(green).unwrap().name = "My green".to_string();

    assert!(picture.rename_input("red.2", "  Lemmon red\n"));
    assert!(picture.rename_input("green.2", "Lemmon green"));
    assert_eq!(picture.input_label("red.2"), "Lemmon red");
    assert_eq!(picture.input_name("red.2"), Some("Lemmon red"));
    assert_eq!(picture.input_label("red.2@stars"), "Lemmon red stars");
    assert_eq!(layer_of(&picture, "red.2").1, "Lemmon red as red");
    assert_eq!(layer_of(&picture, "green.2").1, "My green");
    assert_eq!(
        Row::Input("red.2".to_string()).name(&picture).as_deref(),
        Some("Lemmon red")
    );

    let reopened = Document::from_json(&picture.to_json()).unwrap();
    assert_eq!(reopened.input_label("red.2"), "Lemmon red");
    assert!(crate::studio::describe_edit(&comet_document(), &reopened)
        .contains("Renamed the input R comet to Lemmon red"));

    assert!(picture.rename_input("red.2", ""));
    assert_eq!(picture.input_label("red.2"), "R comet");
    assert_eq!(picture.input_name("red.2"), None);
    assert_eq!(layer_of(&picture, "red.2").1, "R comet as red");
    // The default name, typed, is no name of its own.
    assert!(picture.rename_input("blue.2", "B comet"));
    assert_eq!(picture.input_name("blue.2"), None);

    assert!(!picture.rename_input("red.2@stars", "Trails"));
    assert!(!picture.rename_input("ha", "Hydrogen"));
    // Green keeps its name, which the picture saves.
    assert!(picture.to_json().contains("\"input_names\""));
}

/// A channel's several stacks read by the exposure length of their frames
/// where the picture has a note for each, and by their numbers where it
/// has none.
#[test]
fn a_channel_s_stacks_are_named_for_what_tells_them_apart() {
    let mut picture = document(&["ha", "oiii"]);
    for name in ["ha.2", "oiii.2"] {
        assert!(picture.add_numbered_input(name), "{name}");
    }
    let shown = picture.add_layer_showing("ha.2", None, 0.0, 1.0, BlendMode::Screen);
    let stars = picture.add_layer_showing("ha.2@stars", None, 0.0, 0.0, BlendMode::Screen);
    let mine = picture.add_layer_showing("ha.2", None, 120.0, 1.0, BlendMode::Screen);
    picture.layer_mut(mine).unwrap().name = "Short exposures".to_string();
    let name_of = |document: &Document, id: Uuid| {
        let layer = document.layers().iter().find(|layer| layer.id == id);
        layer.unwrap().name.clone()
    };
    assert_eq!(picture.input_label("ha.2"), "Ha 2");
    assert_eq!(name_of(&picture, shown), "Ha 2 as red");

    let notes = |notes: &[(&str, &str)]| -> std::collections::BTreeMap<String, String> {
        notes
            .iter()
            .map(|(input, note)| (input.to_string(), note.to_string()))
            .collect()
    };
    // A note for a stack the picture does not have, and one for what is
    // no stack, are left out.
    assert!(picture.set_stack_notes(notes(&[
        ("ha", "300 s"),
        ("ha.2", " 60 s "),
        ("sii.2", "60 s"),
        ("ha.2@stars", "60 s"),
    ])));
    assert_eq!(picture.input_label("ha"), "Ha 300 s");
    assert_eq!(picture.input_label("ha.2"), "Ha 60 s");
    assert_eq!(picture.input_label("ha.2@stars"), "Ha 60 s stars");
    assert_eq!(
        picture.input_stack_label("ha.2@stars"),
        "Stars from Ha 60 s"
    );
    assert_eq!(picture.stack_note("ha.2"), Some("60 s"));
    assert_eq!(picture.stack_note("sii.2"), None);
    assert_eq!(picture.stack_note("ha.2@stars"), None);
    // OIII's stacks have no note, and keep their numbers.
    assert_eq!(picture.input_label("oiii"), "OIII");
    assert_eq!(picture.input_label("oiii.2"), "OIII 2");
    // The layers named for the stack take its name; a layer a person
    // named keeps its name.
    assert_eq!(name_of(&picture, shown), "Ha 60 s as red");
    assert!(name_of(&picture, stars).starts_with("Ha 60 s stars"));
    assert_eq!(name_of(&picture, mine), "Short exposures");
    // The stored input names do not change.
    assert!(picture.channels().contains(&"ha.2".to_string()));
    // The same notes again change nothing.
    assert!(!picture.set_stack_notes(notes(&[("ha", "300 s"), ("ha.2", "60 s")])));
    // A stack that is the only one of its channel with a note has no
    // other stack to be told from, and gets none.
    let mut one = document(&["ha", "oiii"]);
    assert!(!one.set_stack_notes(notes(&[("ha", "300 s"), ("ha.2", "60 s")])));
    assert_eq!(one.input_label("ha"), "Ha");

    // The picture saves the notes.
    let reopened = Document::from_json(&picture.to_json()).unwrap();
    assert_eq!(reopened.input_label("ha.2"), "Ha 60 s");

    // A name a person gives comes first, and taking it back gives the
    // stack the picture's name for it. That name, typed, is no name of
    // the person's.
    assert!(picture.rename_input("ha.2", "Core"));
    assert_eq!(picture.input_label("ha.2"), "Core");
    assert_eq!(name_of(&picture, shown), "Core as red");
    assert_eq!(picture.automatic_input_label("ha.2"), "Ha 60 s");
    assert!(picture.rename_input("ha.2", ""));
    assert_eq!(name_of(&picture, shown), "Ha 60 s as red");
    assert!(picture.rename_input("ha.2", "Ha 60 s"));
    assert_eq!(picture.input_name("ha.2"), None);

    // Without the notes, the stacks read by their numbers again.
    assert!(picture.set_stack_notes(notes(&[])));
    assert_eq!(picture.input_label("ha"), "Ha");
    assert_eq!(name_of(&picture, shown), "Ha 2 as red");
    assert!(!picture.to_json().contains("stack_notes"));

    // The comet set's stacks are named for the comet whatever is noted.
    let mut comet = comet_document();
    comet.set_stack_notes(notes(&[("red", "30 s"), ("red.2", "30 s · on the comet")]));
    assert_eq!(comet.input_label("red.2"), "R comet");
    assert_eq!(comet.input_label("red"), "R 30 s");
}

/// Each input's Stretch steps, first to last: the input and the kind of
/// stretch.
fn stretches(document: &Document) -> Vec<(String, String)> {
    document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .filter(|step| step.kind.name() == "Stretch")
        .filter_map(|step| match &step.kind {
            StepKind::Operation { settings, .. } => Some((
                step.band.clone()?,
                settings["model"]["type"].as_str()?.to_string(),
            )),
            _ => None,
        })
        .collect()
}

/// The inputs an LRGB picture shows.
const SHOWN: [&str; 4] = ["luminance", "red", "green", "blue"];

/// The Curves layers in no group.
fn curves_layers(document: &Document) -> Vec<Uuid> {
    document
        .layers()
        .iter()
        .filter(|layer| {
            layer.group.is_none()
                && matches!(&layer.source, LayerSource::Adjust { step } if step.kind.name() == "Curves")
        })
        .map(|layer| layer.id)
        .collect()
}

#[test]
fn the_masked_lrgb_recipe_stretches_its_four_inputs_as_masked_under_a_curves_layer() {
    let channels = ["luminance", "red", "green", "blue", "ha"];
    let mut document = document(&channels);
    document.use_starting_stretch();
    let inputs = names(&channels);
    let masked = recipe("LRGB with a Masked stretch");
    assert!(recipes_for(&inputs).contains(&masked));
    assert!(masked.step_changes().is_some());
    assert!(document.use_recipe(masked, &inputs));

    // The parts are those of LRGB.
    assert_eq!(
        parts(&document),
        [
            ("Color".to_string(), names(&["blue", "green", "red"])),
            ("Luminance".to_string(), names(&["luminance"])),
        ]
    );
    // The four inputs the picture shows are Masked; an input it does not
    // show keeps its stretch.
    for (band, kind) in stretches(&document) {
        let shown = SHOWN.contains(&band.as_str());
        let wanted = if shown { "masked" } else { "layered-hdr" };
        assert_eq!(kind, wanted, "{band}");
    }
    let red = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.band.as_deref() == Some("red"))
        .unwrap();
    let StepKind::Operation { settings, .. } = &red.kind else {
        panic!("a Stretch step is an operation");
    };
    assert_eq!(
        settings["model"]["target_background"],
        MASKED_RECIPE_BACKGROUND
    );
    // Every setting is written out.
    assert_eq!(settings["model"]["iterations"], 100);

    // One Curves layer, on top of the parts, at the amount a new one has.
    let curves = curves_layers(&document);
    assert_eq!(curves.len(), 1);
    assert_eq!(document.layers().last().unwrap().id, curves[0]);
    let LayerSource::Adjust { step } = &document.layers().last().unwrap().source else {
        panic!("the top layer is the Curves layer");
    };
    let StepKind::Operation { settings, .. } = &step.kind else {
        panic!("a Curves step is an operation");
    };
    assert_eq!(*settings, starting_settings("Curves"));
}

#[test]
fn choosing_the_masked_lrgb_recipe_again_keeps_what_the_person_set() {
    let channels = ["luminance", "red", "green", "blue"];
    let mut document = document(&channels);
    document.use_starting_stretch();
    let inputs = names(&channels);
    let masked = recipe("LRGB with a Masked stretch");
    document.use_recipe(masked, &inputs);

    // A Background the person set on a Masked stretch stays.
    let red = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.band.as_deref() == Some("red"))
        .map(|step| step.id)
        .unwrap();
    let (_, step) = document.step(red).unwrap();
    let StepKind::Operation { settings, .. } = &step.kind else {
        panic!("a Stretch step is an operation");
    };
    let mut set = settings.clone();
    set["model"]["target_background"] = serde_json::json!(0.3);
    document.set_step_settings(red, set.clone());

    document.use_recipe(masked, &inputs);
    let (_, step) = document.step(red).unwrap();
    let StepKind::Operation { settings, .. } = &step.kind else {
        panic!("a Stretch step is an operation");
    };
    assert_eq!(*settings, set);
    assert_eq!(curves_layers(&document).len(), 1);

    // Another recipe changes no step: the stretches and the Curves layer
    // stay until the person changes them.
    assert_eq!(recipe("LRGB").step_changes(), None);
    document.use_recipe(recipe("LRGB"), &inputs);
    assert!(stretches(&document)
        .iter()
        .filter(|(band, _)| SHOWN.contains(&band.as_str()))
        .all(|(_, kind)| kind == "masked"));
    assert_eq!(curves_layers(&document).len(), 1);
}

/// The layers of the picture's one part, bottom first: what each shows,
/// its blend, and the amount of its own Black point step if it has one.
fn nebula_layers(document: &Document) -> Vec<(String, BlendMode, Option<f64>)> {
    document
        .layers()
        .iter()
        .filter_map(|layer| {
            let LayerSource::Band { band } = &layer.source else {
                return None;
            };
            let black = layer.steps.iter().find_map(|step| match &step.kind {
                StepKind::Operation {
                    operation,
                    settings,
                    ..
                } if operation == step_operations::BLACK_POINT => settings[AMOUNT].as_f64(),
                _ => None,
            });
            Some((band.clone(), layer.blend, black))
        })
        .collect()
}

/// The own steps of the layer that fills `slot`, in order: each step's
/// name and amount.
fn own_steps(document: &Document, slot: &str) -> Vec<(String, f64)> {
    document
        .layers()
        .iter()
        .find(|layer| layer.slot.as_deref() == Some(slot))
        .unwrap_or_else(|| panic!("a layer fills {slot}"))
        .steps
        .iter()
        .filter_map(|step| match &step.kind {
            StepKind::Operation {
                operation,
                settings,
                ..
            } => Some((operation.clone(), settings[AMOUNT].as_f64()?)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_gold_recipe_screens_sulfur_over_hydrogen_and_oxygen_above_a_black_point() {
    let channels = ["ha", "oiii", "sii"];
    let mut document = document(&channels);
    assert!(document.use_recipe(recipe("Narrowband with sulfur in gold"), &names(&channels)));
    let part = document.parts()[0].id;
    assert_eq!(
        document
            .palette_in(Some(part))
            .map(|used| used.name.as_str()),
        Some(GOLD_PALETTE)
    );
    // Hydrogen and oxygen add together beneath, with no black point, so
    // their skies add to a neutral one; sulfur is screened on top above a
    // black point.
    assert_eq!(
        nebula_layers(&document),
        [
            ("oiii".to_string(), BlendMode::Add, None),
            ("ha".to_string(), BlendMode::Add, None),
            ("sii".to_string(), BlendMode::Screen, Some(0.25)),
        ]
    );
    // Sulfur gets more contrast after its black point: a Curves step at
    // the amount a new one has. The two lines beneath get none.
    assert_eq!(
        own_steps(&document, "sii"),
        [
            (step_operations::BLACK_POINT.to_string(), 0.25),
            (step_operations::CURVES.to_string(), 0.5),
        ]
    );
    assert!(own_steps(&document, "oiii").is_empty());
    assert!(own_steps(&document, "ha").is_empty());
    // No layer is green: every layer's green is at or under the larger of
    // its red and blue.
    for layer in document.layers() {
        if let Some([red, green, blue]) = layer.color {
            assert!(
                green <= red.max(blue) + 1e-6,
                "{}: {:?}",
                layer.name,
                layer.color
            );
        }
    }
    // The base keeps its full colors: a screened layer is left out of the
    // balance of the layers that add.
    let ha = document
        .layers()
        .iter()
        .find(|layer| layer.slot.as_deref() == Some("ha"))
        .unwrap();
    assert_eq!(ha.color, Some([1.0, 0.0, 0.0]));
}

fn set_amount(step: &mut StepRecord, amount: f64) {
    let StepKind::Operation { settings, .. } = &mut step.kind else {
        panic!("the step is an operation");
    };
    settings[AMOUNT] = serde_json::json!(amount);
}

#[test]
fn a_palette_s_black_point_goes_with_the_palette_and_a_person_s_stays() {
    let channels = ["ha", "oiii", "sii"];
    let mut document = document(&channels);
    assert!(document.use_recipe(recipe("Narrowband with sulfur in gold"), &names(&channels)));
    let part = document.parts()[0].id;
    let palette = |name: &str| {
        PALETTES
            .iter()
            .find(|palette| palette.name == name)
            .unwrap()
    };
    // A person moves the black point; the same palette again keeps it.
    let sii = document
        .layers()
        .iter()
        .find(|layer| layer.slot.as_deref() == Some("sii"))
        .unwrap()
        .id;
    set_amount(&mut document.layer_mut(sii).unwrap().steps[0], 0.4);
    document.apply_palette_in(Some(part), palette(GOLD_PALETTE), &Default::default());
    assert_eq!(nebula_layers(&document)[2].2, Some(0.4));
    // The contrast the palette gave sulfur is kept beside it, once.
    assert_eq!(
        own_steps(&document, "sii"),
        [
            (step_operations::BLACK_POINT.to_string(), 0.4),
            (step_operations::CURVES.to_string(), 0.5),
        ]
    );
    // Another palette takes the black point and the contrast with the
    // palette that gave them.
    document.apply_palette_in(Some(part), palette("SHO"), &Default::default());
    assert!(nebula_layers(&document)
        .iter()
        .all(|(_, blend, black)| *blend == BlendMode::Add && black.is_none()));
    for slot in ["ha", "oiii", "sii"] {
        assert!(own_steps(&document, slot).is_empty(), "{slot}");
    }
    // A black point a person adds to a layer of a palette that gives none
    // stays through a change of palette.
    let ha = document
        .layers()
        .iter()
        .find(|layer| layer.slot.as_deref() == Some("ha"))
        .unwrap()
        .id;
    let mut step = StepRecord::new(StepKind::Operation {
        operation: step_operations::BLACK_POINT.to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: starting_settings(step_operations::BLACK_POINT),
    });
    set_amount(&mut step, 0.3);
    document.insert_layer_step(ha, step).unwrap();
    document.apply_palette_in(Some(part), palette("HSO"), &Default::default());
    let kept: Vec<_> = nebula_layers(&document)
        .into_iter()
        .filter(|(_, _, black)| black.is_some())
        .collect();
    assert_eq!(kept, [("ha".to_string(), BlendMode::Add, Some(0.3))]);
    // The other gold palette puts hydrogen on top, with its own black
    // point beside none: the person's is the layer's one.
    document.apply_palette_in(Some(part), palette("SOO, Ha in gold"), &Default::default());
    assert_eq!(
        nebula_layers(&document),
        [
            ("oiii".to_string(), BlendMode::Add, None),
            ("sii".to_string(), BlendMode::Add, None),
            ("ha".to_string(), BlendMode::Screen, Some(0.3)),
        ]
    );
    // Hydrogen had no Curves step, so the palette gives it one.
    assert_eq!(
        own_steps(&document, "ha"),
        [
            (step_operations::BLACK_POINT.to_string(), 0.3),
            (step_operations::CURVES.to_string(), 0.5),
        ]
    );
}

/// The gold recipes link hydrogen and oxygen, the two lines under the
/// sulfur added as light, and change no kind of stretch: the stretches a
/// picture starts with stay, and sulfur keeps a stretch of its own.
#[test]
fn the_gold_recipes_link_hydrogen_and_oxygen_and_keep_the_starting_stretches() {
    let channels = ["ha", "oiii", "sii", "red", "green", "blue"];
    for name in [
        "Narrowband with sulfur in gold",
        "Narrowband with sulfur in gold and RGB stars",
    ] {
        let mut document = document(&channels);
        document.use_starting_stretch();
        let before = stretches(&document);
        assert!(document.stretch_links().is_empty());
        let gold = recipe(name);
        // The question before the recipe is used says what it links.
        assert!(gold
            .step_changes()
            .is_some_and(|words| words.contains("links")));
        assert!(document.use_recipe(gold, &names(&channels)), "{name}");
        assert_eq!(document.stretch_links(), [names(&["ha", "oiii"])], "{name}");
        assert_eq!(stretches(&document), before, "{name}");
        // Chosen again, the recipe changes nothing more.
        let once = document.clone();
        assert!(document.use_recipe(gold, &names(&channels)), "{name}");
        assert_eq!(document.stretch_links(), once.stretch_links(), "{name}");
        assert_eq!(stretches(&document), before, "{name}");
    }
}

/// Hydrogen as luminance: a part over the nebula that blends as luminance
/// at less than full opacity and shows hydrogen in white.
#[test]
fn hydrogen_as_luminance_sets_most_of_the_lightness_of_the_nebula() {
    let channels = ["ha", "oiii", "sii"];
    let mut document = document(&channels);
    let recipe = recipe("Narrowband with hydrogen as luminance");
    assert!(document.use_recipe(recipe, &names(&channels)));
    let parts = document.parts();
    assert_eq!(
        parts
            .iter()
            .map(|part| part.name.as_str())
            .collect::<Vec<_>>(),
        ["Nebula", "Luminance from Ha"]
    );
    let luminance = parts[1];
    assert_eq!(luminance.blend, BlendMode::Luminance);
    assert_eq!(luminance.opacity, 0.7);
    let shown: Vec<_> = document.group_members(luminance.id).collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        shown[0].source,
        LayerSource::Band {
            band: "ha".to_string()
        }
    );
    // White: the layer gives lightness and no color.
    assert_eq!(shown[0].color, Some([1.0, 1.0, 1.0]));
    // The part needs hydrogen.
    assert!(!PartKind::LineLuminance.fits(&names(&["oiii", "sii"])));
}

/// A narrowband core in a color picture: the Nebula part is between the
/// Color part and the RGB stars, behind a mask made from red, green and
/// blue. The mask goes when another recipe replaces the parts.
#[test]
fn a_narrowband_core_shows_only_where_the_color_picture_is_near_white() {
    let channels = ["ha", "oiii", "red", "green", "blue"];
    let mut document = document(&channels);
    let core = recipe("RGB with a narrowband core");
    assert!(core
        .step_changes()
        .is_some_and(|words| words.contains("Bright core")));
    assert!(document.use_recipe(core, &names(&channels)));
    let parts = document.parts();
    assert_eq!(
        parts
            .iter()
            .map(|part| part.name.as_str())
            .collect::<Vec<_>>(),
        ["Color", "Nebula", "RGB stars"]
    );
    let nebula = parts[1];
    assert_eq!(
        document
            .palette_in(Some(nebula.id))
            .map(|used| used.name.as_str()),
        Some("HOO, red and teal")
    );
    let Some(MaskRecord::Shared { mask, inverted }) = nebula.mask else {
        panic!("{:?}", nebula.mask);
    };
    assert!(!inverted);
    let mask = document.mask(mask).unwrap().clone();
    assert_eq!(mask.name, "Bright core");
    assert_eq!(mask.inputs, names(&["red", "green", "blue"]));
    assert_eq!(mask.shape, MaskShape::Value);
    // Near white in all three is nearly all of the mask; mid gray is
    // little of it.
    assert!(mask.shape.apply(0.9 * 0.9 * 0.9) > 0.7);
    assert!(mask.shape.apply(0.5 * 0.5 * 0.5) < 0.15);
    // Only the Nebula part is masked.
    assert!(parts[0].mask.is_none() && parts[2].mask.is_none());
    // Another palette for the Nebula part keeps the mask.
    let sho = PALETTES
        .iter()
        .find(|palette| palette.name == "HOO")
        .unwrap();
    document.apply_palette_in(Some(nebula.id), sho, &Default::default());
    assert_eq!(document.masks().len(), 1);
    assert!(document
        .layers()
        .iter()
        .find(|layer| layer.name == "Nebula")
        .unwrap()
        .mask
        .is_some());
    // Chosen again, the recipe leaves one mask; another recipe leaves none.
    assert!(document.use_recipe(core, &names(&channels)));
    assert_eq!(document.masks().len(), 1);
    assert!(document.use_recipe(recipe("RGB"), &names(&channels)));
    assert!(document.masks().is_empty());
}

/// The bands the document's Star stretch steps are for.
fn star_stretch_bands(document: &Document) -> Vec<String> {
    document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .filter(|step| step.kind.name() == flow_operations::STAR_STRETCH)
        .filter_map(|step| step.band.clone())
        .collect()
}

/// Stars colored from the lines: the stars of hydrogen and oxygen through
/// the palette that takes green from both, screened over the nebula, with
/// one Star stretch for the two.
#[test]
fn stars_colored_from_the_lines_show_hydrogen_and_oxygen_s_stars_with_green_from_both() {
    let channels = ["ha", "oiii", "sii"];
    let mut document = document(&channels);
    let lines = recipe("Narrowband with stars colored from Ha and OIII");
    assert!(document.use_recipe(lines, &names(&channels)));
    let parts = document.parts();
    let stars = parts.last().unwrap();
    assert_eq!(stars.name, "Stars from Ha and OIII");
    assert_eq!(stars.blend, BlendMode::Screen);
    let colors: Vec<(String, [f32; 3])> = document
        .group_members(stars.id)
        .filter_map(|layer| match &layer.source {
            LayerSource::Band { band } => Some((band.clone(), layer.color.unwrap())),
            _ => None,
        })
        .collect();
    let color_of = |input: &str| {
        colors
            .iter()
            .find(|(band, _)| band == input)
            .unwrap_or_else(|| panic!("{input} in {colors:?}"))
            .1
    };
    assert_eq!(colors.len(), 2);
    let (ha, oiii) = (color_of("ha@stars"), color_of("oiii@stars"));
    // Red is hydrogen alone and blue oxygen alone; green is 0.3 of
    // hydrogen and 0.7 of oxygen, so a star equal in both is white.
    for (at, expected) in [1.0, 0.3, 0.0].into_iter().enumerate() {
        assert!((ha[at] - expected).abs() < 1e-5, "{ha:?}");
    }
    for (at, expected) in [0.0, 0.7, 1.0].into_iter().enumerate() {
        assert!((oiii[at] - expected).abs() < 1e-5, "{oiii:?}");
    }
    for at in 0..3 {
        assert!((ha[at] + oiii[at] - 1.0).abs() < 1e-5);
    }
    // One Star stretch, for the group the two lines' stars are in.
    let bands = star_stretch_bands(&document);
    assert_eq!(bands.len(), 1, "{bands:?}");
    assert!(bands[0].ends_with("@stars"), "{bands:?}");
    // Another recipe takes the Star stretch with the part it belonged to.
    assert!(document.use_recipe(recipe("Narrowband"), &names(&channels)));
    assert!(star_stretch_bands(&document).is_empty());
}

/// A recipe with RGB stars keeps the Star stretch of red, green and blue,
/// and takes away the one a part of the lines' stars had.
#[test]
fn a_star_stretch_goes_when_its_part_is_not_in_the_new_recipe() {
    let channels = ["ha", "oiii", "sii", "red", "green", "blue"];
    let mut document = document(&channels);
    let lines = recipe("Narrowband with stars colored from Ha and OIII");
    assert!(document.use_recipe(lines, &names(&channels)));
    let of_lines = star_stretch_bands(&document);
    assert_eq!(of_lines.len(), 1);
    assert!(document.use_recipe(recipe("Narrowband with RGB stars"), &names(&channels)));
    let of_color = star_stretch_bands(&document);
    assert_eq!(of_color.len(), 1);
    assert_ne!(of_color, of_lines);
    // And back: the color stars' stretch goes, the lines' returns.
    assert!(document.use_recipe(lines, &names(&channels)));
    assert_eq!(star_stretch_bands(&document), of_lines);
}

/// The amount of each Star stretch step of the document.
fn star_stretch_amounts(document: &Document) -> Vec<f64> {
    document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .filter(|step| step.kind.name() == flow_operations::STAR_STRETCH)
        .filter_map(|step| match &step.kind {
            StepKind::Operation { settings, .. } => settings[AMOUNT].as_f64(),
            _ => None,
        })
        .collect()
}

/// Stars in color over a Nebula part start with a lower Star stretch than
/// the stars of a color picture, and a Star stretch a person set keeps its
/// amount when the recipe is chosen again.
#[test]
fn stars_over_a_nebula_start_with_a_lower_star_stretch() {
    let channels = ["ha", "oiii", "sii", "red", "green", "blue"];
    for name in [
        "Narrowband with RGB stars",
        "Narrowband with sulfur in gold and RGB stars",
        "Narrowband with stars colored from Ha and OIII",
    ] {
        let mut document = document(&channels);
        assert!(
            document.use_recipe(recipe(name), &names(&channels)),
            "{name}"
        );
        assert_eq!(
            star_stretch_amounts(&document),
            [super::recipe::STAR_STRETCH_OVER_NEBULA],
            "{name}"
        );
    }
    let mut document = document(&channels);
    assert!(document.use_recipe(recipe("RGB with RGB stars"), &names(&channels)));
    assert_eq!(star_stretch_amounts(&document), [5.0]);
    // The step is kept from one recipe with RGB stars to the next, with
    // the amount it has.
    let with_stars = recipe("Narrowband with RGB stars");
    assert!(document.use_recipe(with_stars, &names(&channels)));
    assert_eq!(star_stretch_amounts(&document), [5.0]);
}

/// The Linear fit steps of the document, as the band each is for.
fn linear_fits(document: &Document) -> Vec<String> {
    document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .filter(|step| step.kind.name() == flow_operations::LINEAR_FIT)
        .filter_map(|step| step.band.clone())
        .collect()
}

/// The Aqua hue of each Color mixer step of a part.
fn aqua_hues(document: &Document, part: Uuid) -> Vec<f64> {
    document
        .layers()
        .iter()
        .find(|layer| layer.id == part)
        .unwrap()
        .steps
        .iter()
        .filter_map(|step| match &step.kind {
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == step_operations::COLOR_MIXER => settings["aqua_hue"].as_f64(),
            _ => None,
        })
        .collect()
}

/// A gold recipe fits the lines to hydrogen before it links the two
/// stretches, and turns oxygen's teal toward blue on the Nebula part. Each
/// is added once, and the fit stays when another recipe is chosen.
#[test]
fn a_gold_recipe_fits_the_lines_and_turns_oxygen_toward_blue() {
    let channels = ["ha", "oiii", "sii", "red", "green", "blue"];
    let mut document = document(&channels);
    document.use_starting_stretch();
    assert!(linear_fits(&document).is_empty());
    let gold = recipe("Narrowband with sulfur in gold");
    let words = gold.step_changes().unwrap();
    assert!(words.contains("Linear fit") && words.contains("Color mixer"));
    assert!(document.use_recipe(gold, &names(&channels)));
    assert_eq!(linear_fits(&document), ["lines"]);
    // It names hydrogen as the input the others are fitted to.
    let fit = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == flow_operations::LINEAR_FIT)
        .unwrap();
    let StepKind::Operation { settings, .. } = &fit.kind else {
        panic!("the fit is an operation");
    };
    assert_eq!(settings[FIT_REFERENCE_KEY], "ha");
    assert_eq!(document.control_context(fit.id).stack_group, Some("lines"));
    // The fit is a step of each line, before its stretch.
    for line in ["ha", "oiii", "sii"] {
        let steps: Vec<String> = input_steps(&document, line)
            .iter()
            .filter_map(|step| document.step(step.id))
            .map(|(_, step)| step.kind.name().to_string())
            .collect();
        let fit = steps
            .iter()
            .position(|name| name == flow_operations::LINEAR_FIT);
        let stretch = steps
            .iter()
            .position(|name| name == flow_operations::STRETCH);
        assert!(fit.is_some() && fit < stretch, "{line}: {steps:?}");
    }
    let nebula = document.parts()[0].id;
    assert_eq!(
        aqua_hues(&document, nebula),
        [super::recipe::OXYGEN_TOWARD_BLUE]
    );
    // Every other range of the mixer is as a new step has it.
    let mixer = document.parts()[0]
        .steps
        .iter()
        .find(|step| step.kind.name() == step_operations::COLOR_MIXER)
        .unwrap();
    let StepKind::Operation { settings, .. } = &mixer.kind else {
        panic!("the mixer is an operation");
    };
    let mut plain = starting_settings(step_operations::COLOR_MIXER);
    plain["aqua_hue"] = serde_json::json!(super::recipe::OXYGEN_TOWARD_BLUE);
    assert_eq!(*settings, plain);
    // Chosen again, with or without stars: one fit and one mixer.
    let with_stars = recipe("Narrowband with sulfur in gold and RGB stars");
    assert!(document.use_recipe(with_stars, &names(&channels)));
    assert_eq!(linear_fits(&document), ["lines"]);
    let nebula = document
        .parts()
        .iter()
        .find(|part| part.name == "Nebula")
        .unwrap()
        .id;
    assert_eq!(
        aqua_hues(&document, nebula),
        [super::recipe::OXYGEN_TOWARD_BLUE]
    );
    // Another recipe keeps the fit: it is a step of the inputs, and the
    // person's to remove.
    assert!(document.use_recipe(recipe("Narrowband"), &names(&channels)));
    assert_eq!(linear_fits(&document), ["lines"]);
}

/// The gold palette is colors alone: chosen for a part, it adds no fit and
/// no Color mixer step.
#[test]
fn the_gold_palette_alone_adds_no_fit_and_no_color_mixer() {
    let channels = ["ha", "oiii", "sii"];
    let mut document = document(&channels);
    assert!(document.use_recipe(recipe("Narrowband"), &names(&channels)));
    let part = document.parts()[0].id;
    let palette = PALETTES
        .iter()
        .find(|palette| palette.name == GOLD_PALETTE)
        .unwrap();
    document.apply_palette_in(Some(part), palette, &Default::default());
    assert!(linear_fits(&document).is_empty());
    assert!(aqua_hues(&document, part).is_empty());
}

/// The Multiscale HDR steps of a part, as where each starts and its amount.
fn center_compression(document: &Document, part: Uuid) -> Vec<(f64, f64)> {
    document
        .layers()
        .iter()
        .find(|layer| layer.id == part)
        .unwrap()
        .steps
        .iter()
        .filter_map(|step| match &step.kind {
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == step_operations::MULTISCALE_HDR => Some((
                settings["starts_at"].as_f64().unwrap(),
                settings[AMOUNT].as_f64().unwrap(),
            )),
            _ => None,
        })
        .collect()
}

/// A gold recipe gives its Nebula part one Multiscale HDR step, which
/// starts lower than a new step does: sulfur screened on top brightens the
/// center. The palette alone gives none.
#[test]
fn a_gold_recipe_compresses_the_center_of_its_nebula_part() {
    let channels = ["ha", "oiii", "sii", "red", "green", "blue"];
    for name in [
        "Narrowband with sulfur in gold",
        "Narrowband with sulfur in gold and RGB stars",
    ] {
        let mut document = document(&channels);
        let gold = recipe(name);
        assert!(gold
            .step_changes()
            .is_some_and(|words| words.contains("Multiscale HDR")));
        assert!(document.use_recipe(gold, &names(&channels)), "{name}");
        let nebula = |document: &Document| {
            document
                .parts()
                .iter()
                .find(|part| part.name == "Nebula")
                .unwrap()
                .id
        };
        assert_eq!(
            center_compression(&document, nebula(&document)),
            [(0.5, 0.5)],
            "{name}"
        );
        // Only the Nebula part gets the step.
        for part in document.parts() {
            if part.id != nebula(&document) {
                assert!(center_compression(&document, part.id).is_empty(), "{name}");
            }
        }
    }
    // A palette is colors alone: it adds no step to the part.
    let mut document = document(&["ha", "oiii", "sii"]);
    assert!(document.use_recipe(recipe("Narrowband"), &names(&["ha", "oiii", "sii"])));
    let part = document.parts()[0].id;
    let gold = PALETTES
        .iter()
        .find(|palette| palette.name == GOLD_PALETTE)
        .unwrap();
    document.apply_palette_in(Some(part), gold, &Default::default());
    assert!(center_compression(&document, part).is_empty());
}

/// The link a gold recipe made goes when another recipe replaces it, so
/// the next palette starts from lines stretched apart. A link a person
/// widened stays.
#[test]
fn the_link_a_gold_recipe_made_ends_with_the_recipe() {
    let channels = ["ha", "oiii", "sii", "red", "green", "blue"];
    let gold = recipe("Narrowband with sulfur in gold");
    let mut document = document(&channels);
    document.use_starting_stretch();
    let before = stretches(&document);
    assert!(document.use_recipe(gold, &names(&channels)));
    // The other gold recipe keeps the link.
    let with_stars = recipe("Narrowband with sulfur in gold and RGB stars");
    assert!(document.use_recipe(with_stars, &names(&channels)));
    assert_eq!(document.stretch_links(), [names(&["ha", "oiii"])]);
    // Any other recipe ends it, and each line keeps its kind of stretch.
    assert!(document.use_recipe(recipe("Narrowband"), &names(&channels)));
    assert!(document.stretch_links().is_empty());
    assert_eq!(stretches(&document), before);

    // A link a person widened is not the recipe's.
    assert!(document.use_recipe(gold, &names(&channels)));
    assert!(document.link_stretches(&names(&["ha", "oiii", "sii"])));
    assert!(document.use_recipe(recipe("Narrowband"), &names(&channels)));
    assert_eq!(document.stretch_links(), [names(&["ha", "oiii", "sii"])]);

    // A link a person made under a recipe that links nothing stays too.
    assert!(document.unlink_stretch("sii"));
    assert_eq!(document.stretch_links(), [names(&["ha", "oiii"])]);
    assert!(document.use_recipe(recipe("Narrowband with RGB stars"), &names(&channels)));
    assert_eq!(document.stretch_links(), [names(&["ha", "oiii"])]);
}

/// A person who linked all three lines keeps that link when the recipe is
/// chosen: hydrogen and oxygen are linked with each other already.
#[test]
fn a_gold_recipe_keeps_a_wider_link_a_person_made() {
    let channels = ["ha", "oiii", "sii"];
    let mut document = document(&channels);
    document.use_starting_stretch();
    assert!(document.link_stretches(&names(&channels)));
    let gold = recipe("Narrowband with sulfur in gold");
    assert!(document.use_recipe(gold, &names(&channels)));
    assert_eq!(document.stretch_links(), [names(&channels)]);
}

/// The recipe with a super luminance adds the sum of luminance, red, green
/// and blue as an input and shows it as the picture's luminance, at full
/// opacity as a luminance stack is. Choosing LRGB afterwards takes the sum
/// away. A picture with no luminance stack is offered the sum of its
/// colors instead.
#[test]
fn a_super_luminance_adds_the_input_it_shows() {
    use crate::studio::{flow_operations as op, StageKind};
    let inputs = names(&["luminance", "red", "green", "blue"]);
    let mut document = document(&["luminance", "red", "green", "blue"]);
    let offered: Vec<&str> = recipes_for(&inputs)
        .iter()
        .map(|recipe| recipe.name)
        .collect();
    assert!(
        offered.contains(&"LRGB with a super luminance"),
        "{offered:?}"
    );
    assert!(
        !offered.contains(&"RGB with a synthetic luminance"),
        "{offered:?}"
    );
    let recipe = recipes_for(&inputs)
        .into_iter()
        .find(|recipe| recipe.name == "LRGB with a super luminance")
        .unwrap();
    assert!(recipe.step_changes().unwrap().contains("Super luminance"));
    assert!(document.use_recipe(recipe, &inputs));
    let sum = "luminance@sum".to_string();
    assert!(document.channels().contains(&sum));
    let steps = |document: &Document, stage: StageKind| -> Vec<String> {
        document
            .stage(stage)
            .steps
            .iter()
            .filter(|step| step.band.as_deref() == Some("luminance@sum"))
            .map(|step| step.kind.name().to_string())
            .collect()
    };
    assert_eq!(steps(&document, StageKind::Linear), [op::LINE_SUM]);
    assert_eq!(steps(&document, StageKind::Stretch), [op::STRETCH]);
    let shown = parts(&document);
    assert_eq!(shown.last().unwrap().0, "Super luminance");
    assert_eq!(shown.last().unwrap().1, std::slice::from_ref(&sum));
    let part = *document.parts().last().unwrap();
    assert_eq!(part.blend, BlendMode::Luminance);
    assert_eq!(part.opacity, 1.0);
    // The luminance stack is still an input, though no layer shows it.
    assert!(document.channels().contains(&"luminance".to_string()));

    // Chosen again, nothing is added twice.
    assert!(document.use_recipe(recipe, &inputs));
    assert_eq!(steps(&document, StageKind::Linear).len(), 1);
    // LRGB shows the luminance stack, so the sum goes with its steps.
    let lrgb = recipes_for(&inputs)
        .into_iter()
        .find(|recipe| recipe.name == "LRGB")
        .unwrap();
    assert!(document.use_recipe(lrgb, &inputs));
    assert!(!document.channels().contains(&sum));
    assert!(steps(&document, StageKind::Linear).is_empty());

    // Red, green and blue alone: the sum of the colors, named for red.
    let colors = names(&["red", "green", "blue"]);
    assert!(!PartKind::SuperLuminance.fits(&colors));
    assert!(PartKind::ColorSumLuminance.fits(&colors));
    assert!(!PartKind::ColorSumLuminance.fits(&inputs));
    let mut document = self::document(&["red", "green", "blue"]);
    let recipe = recipes_for(&colors)
        .into_iter()
        .find(|recipe| recipe.name == "RGB with a synthetic luminance")
        .unwrap();
    assert!(document.use_recipe(recipe, &colors));
    assert!(document.channels().contains(&"red@sum".to_string()));
    let shown = parts(&document);
    assert_eq!(shown.last().unwrap().0, "Synthetic luminance from RGB");
    assert_eq!(shown.last().unwrap().1, ["red@sum".to_string()]);
}

/// The recipe with a synthetic luminance adds the input it shows: a
/// Weighted sum step that makes it, a Stretch step of its own, and a part
/// that sets the lightness of the Nebula part at the opacity hydrogen as
/// luminance has. Chosen twice it changes nothing more, a weight a person
/// set stays, and a recipe that does not show the sum takes it away.
#[test]
fn a_luminance_from_the_lines_adds_the_input_it_shows() {
    use crate::studio::{flow_operations as op, line_sum_input, StageKind, StepKind};
    let inputs = names(&["ha", "oiii", "sii"]);
    let mut document = document(&["ha", "oiii", "sii"]);
    let recipe = recipes_for(&inputs)
        .into_iter()
        .find(|recipe| recipe.name == "Narrowband with a synthetic luminance")
        .unwrap();
    assert!(recipe
        .step_changes()
        .unwrap()
        .contains("Synthetic luminance"));
    assert!(document.use_recipe(recipe, &inputs));
    let sum = line_sum_input(1);
    assert_eq!(sum, "ha@sum");
    assert!(document.channels().contains(&sum));
    assert_eq!(document.input_label(&sum), "Synthetic luminance");
    let of_sum = |document: &Document, stage: StageKind| -> Vec<(uuid::Uuid, String)> {
        document
            .stage(stage)
            .steps
            .iter()
            .filter(|step| step.band.as_deref() == Some("ha@sum"))
            .map(|step| (step.id, step.kind.name().to_string()))
            .collect()
    };
    let made = of_sum(&document, StageKind::Linear);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].1, op::LINE_SUM);
    let stretches = of_sum(&document, StageKind::Stretch);
    assert_eq!(stretches.len(), 1);
    let (_, stretch) = document.step(stretches[0].0).unwrap();
    let StepKind::Operation { settings, .. } = &stretch.kind else {
        panic!("a stretch is an operation");
    };
    // The stretch every input starts with, so the skies match.
    assert_eq!(*settings, crate::studio::starting_settings(op::STRETCH));
    // Only the sum's own steps are listed under it: a Linear step for
    // every input does not run on a sum.
    let listed: Vec<&str> = crate::studio::input_steps(&document, &sum)
        .iter()
        .filter_map(|listed| document.step(listed.id))
        .map(|(_, step)| step.kind.name())
        .collect();
    assert_eq!(listed, [op::LINE_SUM, op::STRETCH]);
    // The part is on top, sets lightness, and shows the sum in white.
    let parts = parts(&document);
    assert_eq!(parts.last().unwrap().0, "Synthetic luminance");
    assert_eq!(parts.last().unwrap().1, std::slice::from_ref(&sum));
    let part = *document.parts().last().unwrap();
    assert_eq!(part.blend, BlendMode::Luminance);
    assert_eq!(part.opacity, super::recipe::LINE_LUMINANCE_OPACITY);
    // The sum reads each line's last state, so a line's program records
    // what the store bakes from it, and the sum has a program of its own.
    assert!(super::flow::bakes_last_state(&document, "oiii"));
    assert_eq!(crate::studio::input_program(&document, &sum).len(), 1);
    assert!(crate::studio::input_program(&document, "ha")
        .iter()
        .all(|entry| entry["operation"] != op::LINE_SUM));

    // A weight a person set stays when the recipe is chosen again.
    let manual = serde_json::json!({ "weights": "manual", "ha": 0.6, "oiii": 0.4, "sii": 0.0 });
    document.set_step_settings(made[0].0, manual.clone());
    let inputs = document.channels();
    assert!(document.use_recipe(recipe, &inputs));
    assert_eq!(of_sum(&document, StageKind::Linear), made);
    assert_eq!(of_sum(&document, StageKind::Stretch), stretches);
    let (_, step) = document.step(made[0].0).unwrap();
    assert!(matches!(&step.kind, StepKind::Operation { settings, .. } if *settings == manual));

    // A recipe that does not show the sum takes the input away.
    let plain = recipes_for(&inputs)
        .into_iter()
        .find(|recipe| recipe.name == "Narrowband")
        .unwrap();
    assert!(document.use_recipe(plain, &inputs));
    assert!(!document.channels().contains(&sum));
    assert!(of_sum(&document, StageKind::Linear).is_empty());
    assert!(of_sum(&document, StageKind::Stretch).is_empty());
}
