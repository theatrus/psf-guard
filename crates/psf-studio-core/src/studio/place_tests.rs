use super::flow_operations as op;
use super::*;
use serde_json::Value;
use uuid::Uuid;

fn document(channels: &[&str]) -> Document {
    let settings: Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
    document_from_color_setup("Default", &settings, channels).unwrap()
}

fn names(channels: &[&str]) -> Vec<String> {
    channels.iter().map(|channel| channel.to_string()).collect()
}

fn adjustment(name: &str) -> LayerRecord {
    LayerRecord::new(
        name,
        LayerSource::Adjust {
            step: StepRecord::new(StepKind::Operation {
                operation: name.to_string(),
                accepts: crate::image_steps::Accepts::Display,
                settings: serde_json::json!({ "amount": 0.7 }),
            }),
        },
    )
}

#[test]
fn a_narrowband_document_gets_narrowband_layers() {
    let document = document(&["ha", "oiii", "sii"]);
    let layers: Vec<&str> = document
        .layers()
        .iter()
        .map(|layer| layer.name.as_str())
        .collect();
    assert_eq!(layers, ["OIII as blue", "Ha as green", "SII as red"]);
    assert_eq!(PALETTES[2].name, "SHO");
    assert!(document.uses_palette(&PALETTES[2]));
}

#[test]
fn palettes_are_offered_for_the_inputs_a_document_has() {
    let offered = |channels: &[&str]| -> Vec<&str> {
        palettes_for(&names(channels))
            .into_iter()
            .map(|palette| palette.name)
            .collect()
    };
    assert_eq!(offered(&["red", "green", "blue"]), ["RGB"]);
    assert_eq!(
        offered(&["luminance", "red", "green", "blue"]),
        ["RGB", "LRGB"]
    );
    assert_eq!(
        offered(&["ha", "oiii"]),
        [
            "HOO",
            "HOO, red and teal",
            "HOO, orange and blue",
            "HOO, green from both",
            "HOO, Foraxx"
        ]
    );
    // Three lines are offered in every order, SHO first, which a new
    // document starts with.
    let three: Vec<&str> = offered(&["sii", "ha", "oiii"])
        .into_iter()
        .filter(|name| name.len() == 3 && *name != "HOO")
        .collect();
    assert_eq!(three, ["SHO", "HSO", "SOH", "HOS", "OSH", "OHS"]);
    assert_eq!(
        default_palette(&names(&["sii", "ha", "oiii"]))
            .unwrap()
            .name,
        "SHO"
    );
    // A palette's name gives the inputs shown as red, green and blue.
    for palette in PALETTES
        .iter()
        .filter(|palette| three.contains(&palette.name))
    {
        let letter = |channel: &str| match channel {
            "sii" => 'S',
            "ha" => 'H',
            _ => 'O',
        };
        let by_hue = |hue: f32| {
            let layer = palette
                .layers
                .iter()
                .find(|layer| layer.hue == hue)
                .unwrap();
            letter(layer.channel)
        };
        let shown: String = [by_hue(0.0), by_hue(120.0), by_hue(240.0)].iter().collect();
        assert_eq!(shown, palette.name);
    }
    assert_eq!(
        default_palette(&names(&["luminance", "red", "green", "blue"]))
            .unwrap()
            .name,
        "LRGB"
    );
}

#[test]
fn a_palette_of_any_hues_sums_to_full_scale() {
    let mut document = document(&["ha", "oiii", "sii"]);
    let palette = PALETTES
        .iter()
        .find(|palette| palette.name == "SHO, gold and teal")
        .unwrap();
    document.apply_palette(palette);
    assert!(document.uses_palette(palette));
    let sum = document.layers().iter().fold([0.0f32; 3], |sum, layer| {
        let color = layer.color.unwrap();
        [sum[0] + color[0], sum[1] + color[1], sum[2] + color[2]]
    });
    let brightest = sum.iter().copied().fold(0.0, f32::max);
    assert!((brightest - 1.0).abs() < 1e-5, "{sum:?}");
    assert_eq!(document.layers()[1].name, "Ha as gold");
}

#[test]
fn another_palette_keeps_a_layers_mask_and_the_layers_above() {
    let mut document = document(&["ha", "oiii", "sii"]);
    let ha = document.layers()[1].id;
    document
        .paint_layer_mask(
            ha,
            Stroke {
                points: vec![[1.0, 1.0]],
                radius: 4.0,
                hardness: 0.5,
                mode: StrokeMode::Add,
                opacity: None,
            },
        )
        .unwrap();
    document
        .insert_layer(usize::MAX, adjustment("Exposure"))
        .unwrap();
    let hso = PALETTES
        .iter()
        .find(|palette| palette.name == "HSO")
        .unwrap();
    document.apply_palette(hso);
    let layers = document.layers();
    assert_eq!(layers.len(), 4);
    // HSO reads Ha, SII, OIII from the top.
    assert_eq!(layers[2].name, "Ha as red");
    assert!(layers[2].mask.is_some());
    assert_eq!(layers[3].name, "Exposure");
}

#[test]
fn hue_and_color_convert_both_ways() {
    for (hue, saturation, value) in [(0.0, 1.0, 1.0), (45.0, 0.9, 0.6), (195.0, 0.5, 1.0)] {
        let (h, s, v) = hue_of(color_from_hue(hue, saturation, value));
        assert!(
            (h - hue).abs() < 1e-3 && (s - saturation).abs() < 1e-4 && (v - value).abs() < 1e-5
        );
    }
    assert_eq!(hue_of([0.5; 3]), (0.0, 0.0, 0.5));
}

#[test]
fn an_adjustment_belongs_to_one_layer_or_to_the_stack() {
    let mut document = document(&["red", "green", "blue"]);
    let red = document.layers()[0].id;
    let exposure = adjustment("Exposure");
    let id = exposure.id;
    document.insert_layer(1, exposure).unwrap();
    assert_eq!(document.layers().len(), 4);

    let step = document.attach_adjustment(id, red).unwrap();
    assert_eq!(document.layers().len(), 3);
    assert_eq!(document.layer_of_step(step), Some(red));
    let (stage, own) = document.step(step).unwrap();
    assert_eq!((stage, own.kind.name()), (StageKind::Combine, "Exposure"));

    // The layer's own adjustment moves with the layer.
    document.move_layer(red, 2);
    assert_eq!(document.layers()[2].steps.len(), 1);

    // What was set on the layer's own adjustment comes back with it.
    assert!(document.set_step_opacity(step, 0.4));
    let layer = document.detach_adjustment(step).unwrap();
    let layers = document.layers();
    assert_eq!(layers.len(), 4);
    assert_eq!(layers[3].opacity, 0.4);
    assert_eq!(layers[3].id, layer);
    assert!(layers[2].steps.is_empty());
    // The same step, kept by the layer: found by its id.
    let kept = layers[3].source.adjustment_step().unwrap();
    assert_eq!(kept.id, step);
    assert_eq!(kept.kind.name(), "Exposure");
    assert_eq!(document.layer_of_adjustment(step), Some(layer));
}

#[test]
fn an_adjustment_cannot_belong_to_another_adjustment() {
    let mut document = document(&["red", "green", "blue"]);
    let (first, second) = (adjustment("Exposure"), adjustment("Curves"));
    let (a, b) = (first.id, second.id);
    document.insert_layer(usize::MAX, first).unwrap();
    document.insert_layer(usize::MAX, second).unwrap();
    assert!(document.attach_adjustment(a, b).is_err());
    assert!(document
        .attach_adjustment(document.layers()[0].id, document.layers()[1].id)
        .is_err());
    assert_eq!(document.layers().len(), 5);
}

#[test]
fn an_input_lists_its_own_steps_and_the_shared_ones_it_has_not_replaced() {
    let mut document = document(&["red", "green", "blue"]);
    let named = |document: &Document, channel: &str| -> Vec<(String, bool)> {
        input_steps(document, channel)
            .into_iter()
            .map(|row| {
                let (_, step) = document.step(row.id).unwrap();
                (step.kind.name().to_string(), row.shared)
            })
            .collect()
    };
    let before = named(&document, "green");
    assert!(before.contains(&(op::BACKGROUND.to_string(), true)));
    assert!(before.contains(&(op::STRETCH.to_string(), false)));

    let shared = input_steps(&document, "green")
        .into_iter()
        .find(|row| document.step(row.id).unwrap().1.kind.name() == op::BACKGROUND)
        .unwrap()
        .id;
    assert_eq!(shared_step_of(&document, shared), None);
    let own = own_step_for_channel(&mut document, shared, "green").unwrap();
    assert_eq!(shared_step_of(&document, own), Some(shared));
    let after = named(&document, "green");
    assert!(after.contains(&(op::BACKGROUND.to_string(), false)));
    assert!(!after.contains(&(op::BACKGROUND.to_string(), true)));
    // The other inputs still follow the shared step.
    assert!(named(&document, "red").contains(&(op::BACKGROUND.to_string(), true)));
    // A deconvolution of one input runs as well as the shared one.
    let tool = StepRecord::new(StepKind::Operation {
        operation: op::DECONVOLUTION.to_string(),
        accepts: crate::image_steps::Accepts::Linear,
        settings: serde_json::Value::Null,
    });
    assert!(!replaces_shared_step(StageKind::Linear, &tool));
    // Without its own step, the input follows the shared one again.
    document.remove_step(own);
    assert_eq!(named(&document, "green"), before);
}

#[test]
fn a_place_before_the_stretch_is_labelled_as_a_preview() {
    let document = document(&["ha", "oiii", "sii"]);
    let steps = input_steps(&document, "ha");
    let last = steps.last().unwrap().id;
    let stretched = Place::Input {
        channel: "ha".to_string(),
        after: Some(last),
    };
    assert_eq!(stretched.label(&document), "Ha · after Stretch");
    assert_eq!(
        Row::InputStack("ha".to_string())
            .place(false)
            .label(&document),
        "Ha · as stacked · view stretch, not saved"
    );
    let before = stretched.before(&document);
    assert_ne!(before, stretched);

    // A second stretch of the input is told from the first.
    let mut twice = document.clone();
    let (stage, first) = twice.step(last).unwrap();
    let second = StepRecord::new(first.kind.clone()).for_band("ha");
    let second_id = second.id;
    twice.insert_step(stage, usize::MAX, second).unwrap();
    assert_eq!(stretched.label(&twice), "Ha · after Stretch 1");
    let again = Place::Input {
        channel: "ha".to_string(),
        after: Some(second_id),
    };
    assert_eq!(again.label(&twice), "Ha · after Stretch 2");
    assert_eq!(again.before(&twice), stretched);
    assert_eq!(
        plan(&twice, &again.view()).channels[0].stretch,
        PlannedStretch::Document(vec![last, second_id])
    );
    assert!(before.label(&document).ends_with("view stretch, not saved"));

    // The pane's marker says which stretch draws it, and the name leaves
    // the stretch out.
    assert_eq!(before.stretch_shown(&document), Some(StretchShown::View));
    assert!(!before.name(&document).contains("view stretch"));
    assert_eq!(
        stretched.stretch_shown(&document),
        Some(StretchShown::Document)
    );
    assert_eq!(stretched.name(&document), stretched.label(&document));
    // With one of the three inputs not stretched, the final picture is
    // drawn with both.
    let mut partly = document.clone();
    let stretches: Vec<Uuid> = input_steps(&partly, "oiii")
        .into_iter()
        .filter(|row| {
            partly
                .step(row.id)
                .is_some_and(|(stage, _)| stage == StageKind::Stretch)
        })
        .map(|row| row.id)
        .collect();
    assert!(!stretches.is_empty());
    for id in stretches {
        partly.remove_step(id);
    }
    assert_eq!(
        Place::Final.stretch_shown(&partly),
        Some(StretchShown::Both { view: 1, of: 3 })
    );
    assert_eq!(
        Place::Final.stretch_shown(&document),
        Some(StretchShown::Document)
    );
    // A mask draws no input.
    assert_eq!(Place::Mask(Uuid::new_v4()).stretch_shown(&document), None);
}

#[test]
fn before_a_layer_is_the_stack_beneath_it() {
    let mut document = document(&["red", "green", "blue"]);
    let exposure = adjustment("Exposure");
    let id = exposure.id;
    document.insert_layer(usize::MAX, exposure).unwrap();
    let blue = document.layers()[2].id;
    let place = Row::Layer(id).place(false);
    assert_eq!(
        place.before(&document),
        Place::Layer {
            layer: blue,
            alone: false
        }
    );
    assert_eq!(Place::Final.before(&document), Place::Combined);
    let bottom = Place::Layer {
        layer: document.layers()[0].id,
        alone: false,
    };
    assert_eq!(bottom.before(&document), bottom);
}

#[test]
fn splits_choose_their_panes_from_the_selection() {
    let document = document(&["red", "green", "blue"]);
    let green = Row::Input("green".to_string()).place(false);
    // The final picture alone, whichever row is selected.
    assert_eq!(panes(Split::Final, &green, &document), [Place::Final]);
    assert_eq!(
        panes(Split::One, &green, &document),
        std::slice::from_ref(&green)
    );

    // The final picture is always the last pane, and is not repeated.
    assert_eq!(
        panes(Split::WithPicture, &green, &document),
        [green.clone(), Place::Final]
    );
    assert_eq!(
        panes(Split::WithPicture, &Place::Final, &document),
        [Place::Final]
    );
    let mask = Place::Mask(Uuid::new_v4());
    assert_eq!(
        panes(Split::WithPicture, &mask, &document),
        [mask.clone(), Place::Final]
    );
    assert_eq!(
        panes(Split::BeforeAndAfter, &Place::Final, &document),
        [Place::Combined, Place::Final]
    );
    assert_eq!(
        panes(Split::BeforeAndAfter, &Place::Combined, &document).last(),
        Some(&Place::Final)
    );
}

#[test]
fn a_step_of_one_layer_is_found_changed_and_removed_like_any_step() {
    let mut document = document(&["red", "green", "blue"]);
    let red = document.layers()[0].id;
    let exposure = adjustment("Exposure");
    let id = exposure.id;
    document.insert_layer(usize::MAX, exposure).unwrap();
    let step: Uuid = document.attach_adjustment(id, red).unwrap();
    assert!(document.set_step_settings(step, serde_json::json!({ "amount": 1.5 })));
    assert!(document.set_step_enabled(step, false));
    let removed = document.remove_step(step).unwrap();
    assert!(!removed.enabled);
    assert!(document.layers()[0].steps.is_empty());
}

#[test]
fn before_a_layers_own_edit_is_the_layer_without_it() {
    let mut document = document(&["red", "green", "blue"]);
    let red = document
        .layers()
        .iter()
        .find(|layer| layer.name == "R as red")
        .unwrap()
        .id;
    let mut steps = Vec::new();
    for name in ["Exposure", "Curves"] {
        let layer = adjustment(name);
        let id = layer.id;
        document.insert_layer(usize::MAX, layer).unwrap();
        steps.push(document.attach_adjustment(id, red).unwrap());
    }
    let own = |document: &Document, place: &Place| plan(document, &place.view()).own_steps;

    let second = Row::LayerStep {
        layer: red,
        step: steps[1],
    }
    .place(false);
    assert_eq!(own(&document, &second), steps);
    assert_eq!(second.label(&document), "R as red · alone · after Curves");

    let first = second.before(&document);
    assert_eq!(own(&document, &first), [steps[0]]);

    let none = first.before(&document);
    assert!(own(&document, &none).is_empty());
    assert_eq!(
        none.label(&document),
        "R as red · alone · before its own edits"
    );
    assert_eq!(none.before(&document), none);

    // A view of the whole stack applies every own edit that is on.
    document.set_step_enabled(steps[0], false);
    assert_eq!(own(&document, &Place::Combined), [steps[1]]);
    assert_eq!(
        panes(Split::Wipe, &second, &document),
        [second.before(&document), second.clone()]
    );
}

/// The stack's layers, bottom first, as "name" or "name in group".
fn stack_of(document: &Document) -> Vec<String> {
    document
        .layers()
        .iter()
        .map(|layer| match layer.group {
            Some(_) => format!("{} in group", layer.name),
            None => layer.name.clone(),
        })
        .collect()
}

#[test]
fn a_group_keeps_its_members_beneath_it_and_moves_with_them() {
    let mut document = document(&["red", "green", "blue"]);
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    let group = document.group_layer(ids[1]).unwrap();
    assert_eq!(
        stack_of(&document),
        ["B as blue", "G as green in group", "Group", "R as red"]
    );
    // The group blends as the layer it was made around did.
    assert_eq!(document.layers()[2].blend, BlendMode::Add);
    // A group can go in a group, and leaves it when that group goes.
    let outer = document.group_layer(group).unwrap();
    assert_eq!(document.ancestors(ids[1]), [outer, group]);
    assert!(document.ungroup(outer));
    assert_eq!(
        stack_of(&document),
        ["B as blue", "G as green in group", "Group", "R as red"]
    );

    // Red joins the group, on top of green.
    assert!(document.place_layer(ids[2], 2, Some(group)));
    assert_eq!(
        stack_of(&document),
        [
            "B as blue",
            "G as green in group",
            "R as red in group",
            "Group"
        ]
    );
    assert_eq!(document.group_members(group).count(), 2);

    // The group moves to the bottom with its members.
    assert!(document.place_layer(group, 0, None));
    assert_eq!(
        stack_of(&document),
        [
            "G as green in group",
            "R as red in group",
            "Group",
            "B as blue"
        ]
    );

    // Green leaves the group for the top of the stack.
    assert!(document.place_layer(ids[1], 4, None));
    assert_eq!(
        stack_of(&document),
        ["R as red in group", "Group", "B as blue", "G as green"]
    );

    assert!(document.ungroup(group));
    assert_eq!(stack_of(&document), ["R as red", "B as blue", "G as green"]);
    assert!(!document.ungroup(ids[0]));
    assert_eq!(document.layers().len(), 3);
}

#[test]
fn a_view_blends_a_group_on_its_own() {
    let mut document = document(&["red", "green", "blue"]);
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    let group = document.group_layer(ids[1]).unwrap();
    document.place_layer(ids[2], 2, Some(group));
    let entries = |place: Place| -> Vec<&'static str> {
        plan(&document, &place.view())
            .stack
            .iter()
            .map(|entry| match entry {
                StackEntry::Band { .. } => "band",
                StackEntry::Adjustment { .. } => "adjustment",
                StackEntry::GroupBegin { .. } => "begin",
                StackEntry::GroupEnd { .. } => "end",
                StackEntry::Made { .. } => "made",
            })
            .collect()
    };
    assert_eq!(
        entries(Place::Combined),
        ["band", "begin", "band", "band", "end"]
    );
    // The group alone is its members and itself.
    let alone = Place::Layer {
        layer: group,
        alone: true,
    };
    assert_eq!(entries(alone.clone()), ["begin", "band", "band", "end"]);
    // A group on its own keeps its colors.
    assert!(!plan(&document, &alone.view()).gray);
    // A view that stops inside the group shows the group so far.
    let part = Place::Layer {
        layer: ids[1],
        alone: false,
    };
    assert_eq!(entries(part), ["band", "begin", "band", "end"]);
    // One member alone is shown as it is.
    let member = Place::Layer {
        layer: ids[1],
        alone: true,
    };
    assert_eq!(entries(member.clone()), ["band"]);
    // A member on its own is one input, drawn in gray.
    assert!(plan(&document, &member.view()).gray);
    // Before the group is the stack beneath its members.
    let whole = Place::Layer {
        layer: group,
        alone: false,
    };
    assert_eq!(
        whole.before(&document),
        Place::Layer {
            layer: ids[0],
            alone: false
        }
    );
}

#[test]
fn a_clipped_layer_is_clipped_to_the_layer_beneath_it() {
    let mut document = document(&["red", "green", "blue"]);
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    let clip_of = |document: &Document, layer: Uuid| {
        plan(document, &Place::Combined.view())
            .stack
            .iter()
            .find_map(|entry| match entry {
                StackEntry::Band {
                    layer: own, clip, ..
                } if *own == layer => Some(*clip),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(clip_of(&document, ids[2]), None);

    // Two clipped layers share the unclipped layer beneath them.
    document.layer_mut(ids[1]).unwrap().clipped = true;
    document.layer_mut(ids[2]).unwrap().clipped = true;
    assert_eq!(clip_of(&document, ids[1]), Some(ids[0]));
    assert_eq!(clip_of(&document, ids[2]), Some(ids[0]));
    let clipped_to = |document: &Document, base: Uuid| -> Vec<Uuid> {
        crate::studio::layers_clipped_to(document, base)
            .map(|layer| layer.id)
            .collect()
    };
    assert_eq!(clipped_to(&document, ids[0]), ids[1..3]);
    // A layer that is not clipped is clipped to none, whatever is beneath it.
    document.layer_mut(ids[2]).unwrap().clipped = false;
    assert_eq!(clipped_to(&document, ids[0]), ids[1..2]);
    assert!(clipped_to(&document, ids[1]).is_empty());
    document.layer_mut(ids[2]).unwrap().clipped = true;
    // The bottom layer has nothing to be clipped to.
    document.layer_mut(ids[0]).unwrap().clipped = true;
    assert_eq!(clip_of(&document, ids[0]), None);
    document.layer_mut(ids[0]).unwrap().clipped = false;

    // A layer above a group is clipped to the group, not to a member.
    document.layer_mut(ids[1]).unwrap().clipped = false;
    let group = document.group_layer(ids[1]).unwrap();
    assert_eq!(clip_of(&document, ids[2]), Some(group));
}

#[test]
fn a_foraxx_palette_mixes_inputs_by_their_signal() {
    let mut document = document(&["ha", "oiii", "sii"]);
    let foraxx = PALETTES
        .iter()
        .find(|palette| palette.name == "SHO, Foraxx")
        .unwrap();
    // A plain palette is the default; a person chooses a dynamic one.
    assert_eq!(
        default_palette(&names(&["ha", "oiii", "sii"]))
            .unwrap()
            .name,
        "SHO"
    );
    assert!(palettes_for(&names(&["ha", "oiii"]))
        .iter()
        .any(|palette| palette.name == "HOO, Foraxx"));

    document.apply_palette(foraxx);
    assert!(document.uses_palette(foraxx));
    assert!(!document.uses_palette(&PALETTES[2]));
    let layers = document.layers();
    assert_eq!(layers.len(), 5);
    // Each layer keeps its full color: masks that sum to 1 share red and
    // green between two inputs.
    assert!(layers.iter().all(|layer| {
        let color = layer.color.unwrap();
        color.iter().copied().fold(0.0, f32::max) == 1.0
    }));
    // Two masks serve four layers: each mask and its inverse.
    let masks = document.masks();
    assert_eq!(masks.len(), 2);
    assert_eq!(masks[0].name, "OIII signal");
    assert_eq!(masks[1].name, "Ha × OIII signal");
    assert_eq!(
        layers[4].mask,
        Some(MaskRecord::Shared {
            mask: masks[0].id,
            inverted: false,
        })
    );
    assert_eq!(
        layers[3].mask,
        Some(MaskRecord::Shared {
            mask: masks[0].id,
            inverted: true,
        })
    );
    assert_eq!(document.layers_using_mask(masks[1].id).count(), 2);
    assert_eq!(layers[0].mask, None);

    // Back to a plain palette, the shared masks are gone.
    document.apply_palette(&PALETTES[2]);
    assert!(document.layers().iter().all(|layer| layer.mask.is_none()));
    assert!(document.masks().is_empty());

    // The power of inverted pixels lifts faint signal and keeps the ends.
    assert_eq!(MaskShape::PowerOfInverse.apply(0.0), 0.0);
    assert_eq!(MaskShape::PowerOfInverse.apply(1.0), 1.0);
    assert!(MaskShape::PowerOfInverse.apply(0.1) > 0.1);
    assert_eq!(MaskShape::Value.apply(0.25), 0.25);
}

#[test]
fn a_view_lists_every_input_for_computed_masks() {
    let document = document(&["ha", "oiii", "sii"]);
    let first = document.layers()[0].id;
    let alone = Place::Layer {
        layer: first,
        alone: true,
    };
    let planned = plan(&document, &alone.view());
    assert_eq!(planned.channels.len(), 1);
    let inputs: Vec<&str> = planned
        .inputs
        .iter()
        .map(|input| input.channel.as_str())
        .collect();
    assert_eq!(inputs, ["ha", "oiii", "sii"]);
    assert!(planned
        .inputs
        .iter()
        .all(|input| matches!(input.stretch, PlannedStretch::Document(_))));
}

#[test]
fn another_input_for_a_slot_remakes_the_layers_and_masks_and_keeps_the_tweaks() {
    let mut document = document(&["ha", "oiii", "sii"]);
    let foraxx = PALETTES
        .iter()
        .find(|palette| palette.name == "SHO, Foraxx")
        .unwrap();
    document.apply_palette(foraxx);
    assert_eq!(foraxx.slots(), ["ha", "oiii", "sii"]);

    // A person tweaks a mask and a layer.
    let mask = document.masks()[0].id;
    document.mask_mut(mask).unwrap().reach = 0.6;
    assert!(document.touch_up_mask(
        mask,
        Stroke {
            points: vec![[10.0, 10.0]],
            radius: 5.0,
            hardness: 0.5,
            mode: StrokeMode::Subtract,
            opacity: None,
        }
    ));
    let sii_layer = document.layers()[4].id;
    document.layer_mut(sii_layer).unwrap().opacity = 0.5;

    // The OIII slot is given the SII input.
    assert!(document.set_palette_input("oiii", "sii"));
    let layers = document.layers();
    assert_eq!(layers.len(), 5);
    // The layer is the one it was.
    assert_eq!((layers[4].id, layers[4].opacity), (sii_layer, 0.5));
    // The layers that showed the slot show its new input.
    assert_eq!(layers[0].name, "SII as blue");
    assert!(matches!(&layers[1].source, LayerSource::Band { band } if band == "sii"));
    // The mask is the one it was, reading the new input, tweaks kept.
    let remade = document.mask(mask).unwrap();
    assert_eq!(remade.inputs, ["sii"]);
    assert_eq!(remade.name, "SII signal");
    assert_eq!((remade.reach, remade.touch_ups.len()), (0.6, 1));
    assert_eq!(document.masks()[1].inputs, ["ha", "sii"]);
    assert_eq!(document.palette.as_ref().unwrap().inputs["oiii"], "sii");
    assert!(document.uses_palette(foraxx));

    // A slot the palette does not have is refused.
    assert!(!document.set_palette_input("red", "ha"));

    // Removing a mask leaves its layers showing everywhere.
    document.remove_mask(mask);
    assert!(document.layers()[4].mask.is_none());
    assert_eq!(document.masks().len(), 1);
}

#[test]
fn the_stars_of_an_input_are_stretched_as_the_input_is() {
    let document = document(&["ha", "oiii", "sii"]);
    let stretch = |channel: &str| {
        let view = View {
            subject: Subject::Channel(channel.to_string()),
            up_to: UpTo::Final,
            stretch: DisplayStretch::Document,
            own_until: None,
        };
        plan(&document, &view).channels[0].stretch.clone()
    };
    assert!(matches!(stretch("ha"), PlannedStretch::Document(_)));
    assert_eq!(stretch("ha@stars"), stretch("ha"));
    // Stars with a stretch of their own take it in place of their input's.
    let mut own = document.clone();
    let ha_stretch = own
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.band.as_deref() == Some("ha"))
        .unwrap()
        .clone();
    let mut stars_stretch = StepRecord::new(ha_stretch.kind.clone());
    stars_stretch.band = Some("ha@stars".to_string());
    let stars_id = stars_stretch.id;
    own.insert_step(StageKind::Stretch, usize::MAX, stars_stretch)
        .unwrap();
    let planned = |document: &Document, channel: &str| {
        let view = View {
            subject: Subject::Channel(channel.to_string()),
            up_to: UpTo::Final,
            stretch: DisplayStretch::Document,
            own_until: None,
        };
        plan(document, &view).channels[0].stretch.clone()
    };
    assert_eq!(
        planned(&own, "ha@stars"),
        PlannedStretch::Document(vec![stars_id])
    );
    assert_eq!(planned(&own, "ha"), planned(&document, "ha"));
    assert_eq!(channel_label("ha@stars"), "Ha stars");
    // A palette leaves the stars layer where it is.
    let mut layered = document.clone();
    let mut stars = LayerRecord::new(
        "Ha stars",
        LayerSource::Band {
            band: "ha@stars".to_string(),
        },
    );
    stars.blend = BlendMode::Screen;
    let stars_id = stars.id;
    layered.insert_layer(usize::MAX, stars).unwrap();
    layered.apply_palette(&PALETTES[4]);
    assert_eq!(layered.layers().last().unwrap().id, stars_id);
    assert!(layered.uses_palette(&PALETTES[4]));

    // PSF Guard's settings have no place for the stars input.
    let mut with_stars = document.clone();
    let stars = StepRecord::new(StepKind::Operation {
        operation: op::STRETCH.to_string(),
        accepts: crate::image_steps::Accepts::Linear,
        settings: serde_json::json!({ "model": { "type": "identity" } }),
    })
    .for_band("ha@stars");
    with_stars
        .insert_step(StageKind::Stretch, usize::MAX, stars)
        .unwrap();
    assert_eq!(
        color_setup_from_document(&with_stars).unwrap(),
        color_setup_from_document(&document).unwrap()
    );
}

#[test]
fn a_color_groups_tools_belong_to_its_inputs_and_stay_out_of_psf_guards_setup() {
    let mut document = document(&["red", "green", "blue", "ha", "oiii"]);
    let before = color_setup_from_document(&document).unwrap();
    let group_step = |band: &str| {
        super::tool_step(serde_json::json!({ "provider": "sxt", "parameters": {} })).for_band(band)
    };
    let rgb = group_step("rgb");
    let lines = group_step("lines");
    let (rgb_id, lines_id) = (rgb.id, lines.id);
    document.insert_step(StageKind::Linear, 0, rgb).unwrap();
    document.insert_step(StageKind::Linear, 0, lines).unwrap();
    let listed = |channel: &str| -> Vec<Uuid> {
        input_steps(&document, channel)
            .into_iter()
            .map(|row| row.id)
            .collect()
    };
    for channel in ["red", "green", "blue"] {
        assert!(listed(channel).contains(&rgb_id), "{channel}");
        assert!(!listed(channel).contains(&lines_id), "{channel}");
    }
    for channel in ["ha", "oiii"] {
        assert!(listed(channel).contains(&lines_id), "{channel}");
        assert!(!listed(channel).contains(&rgb_id), "{channel}");
    }
    // PSF Guard removes stars on each channel stack alone: the groups'
    // steps are not part of the color setup.
    assert_eq!(color_setup_from_document(&document).unwrap(), before);
}

/// The layers' names, top first, as the layer list shows them.
fn listed(document: &Document) -> Vec<String> {
    document
        .layers()
        .iter()
        .rev()
        .map(|layer| layer.name.clone())
        .collect()
}

#[test]
fn a_palette_reads_top_down_in_its_order_with_luminance_on_top() {
    assert_eq!(
        listed(&document(&["red", "green", "blue"])),
        ["R as red", "G as green", "B as blue"]
    );
    // A luminance layer does not add, so it stays on top.
    assert_eq!(
        listed(&document(&["red", "green", "blue", "luminance"])),
        ["L as luminance", "R as red", "G as green", "B as blue"]
    );
}

#[test]
fn a_document_saved_bottom_up_reads_top_down_when_opened() {
    let made = document(&["ha", "oiii", "sii"]);
    // Before, a palette stacked its layers in its own order from the
    // bottom, so SHO read OIII, Ha, SII from the top.
    let mut saved: Value = serde_json::to_value(&made).unwrap();
    let combine = saved["stages"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|stage| stage["kind"] == "combine")
        .unwrap();
    combine["layers"].as_array_mut().unwrap().reverse();
    let mut old: Document = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(listed(&old), ["OIII as blue", "Ha as green", "SII as red"]);
    assert!(old.list_palette_layers_top_down());
    assert_eq!(listed(&old), ["SII as red", "Ha as green", "OIII as blue"]);
    // Done once: a second pass leaves the layers as they are.
    assert!(!old.list_palette_layers_top_down());

    // A run with a clipped layer is left as it was: clipping depends on
    // the order.
    let mut clipped: Document = serde_json::from_value(saved).unwrap();
    let top = clipped.layers().last().unwrap().id;
    clipped.layer_mut(top).unwrap().clipped = true;
    assert!(!clipped.list_palette_layers_top_down());
    assert_eq!(
        listed(&clipped),
        ["OIII as blue", "Ha as green", "SII as red"]
    );
}

#[test]
fn a_layer_steps_past_its_neighbour_and_a_group_moves_whole() {
    // Bottom first: R as red, then a group of G and B, then an adjustment.
    let mut document = document(&["red", "green", "blue"]);
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    // Stored bottom first as B, G, R; R is on top.
    let (blue, green, red) = (ids[0], ids[1], ids[2]);
    let group = document.group_layer(green).unwrap();
    document.place_layer(blue, 2, Some(group));
    let exposure = adjustment("Exposure");
    document.insert_layer(usize::MAX, exposure.clone()).unwrap();
    assert_eq!(
        listed(&document),
        ["Exposure", "R as red", "Group", "B as blue", "G as green"]
    );

    // A member moves within its group, and stops at its ends.
    assert!(document.step_layer(green, true));
    assert_eq!(listed(&document)[3..], ["G as green", "B as blue"]);
    assert!(!document.step_layer(green, true));

    // A top-level layer steps past a whole group.
    assert!(document.step_layer(red, false));
    assert_eq!(
        listed(&document),
        ["Exposure", "Group", "G as green", "B as blue", "R as red"]
    );
    assert!(!document.step_layer(red, false));

    // A group moves with its members, past the next top-level entry.
    assert!(document.step_layer(group, true));
    assert_eq!(
        listed(&document),
        ["Group", "G as green", "B as blue", "Exposure", "R as red"]
    );
    assert!(!document.step_layer(group, true));
    assert!(document.step_layer(group, false));
    assert!(document.step_layer(group, false));
    assert_eq!(
        listed(&document),
        ["Exposure", "R as red", "Group", "G as green", "B as blue"]
    );
}

#[test]
fn groups_nest_as_deep_as_seiza_draws_them() {
    let mut document = document(&["red", "green", "blue"]);
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    // Green in a group, in a group, and so on.
    let mut groups = Vec::new();
    for _ in 0..super::MAX_GROUP_DEPTH {
        groups.push(document.group_layer(ids[1]).unwrap());
    }
    assert!(document.group_layer(ids[1]).is_err());
    assert_eq!(document.ancestors(ids[1]).len(), super::MAX_GROUP_DEPTH);
    // The outermost group moves as one block, with every group inside it.
    let outermost = *groups.first().unwrap();
    assert_eq!(
        document.block_of(outermost).map(|block| block.count()),
        Some(1 + super::MAX_GROUP_DEPTH)
    );
    assert!(document.place_layer(outermost, 0, None));
    assert_eq!(document.layers().last().unwrap().id, ids[2]);
    // The view opens each group and closes them in turn.
    let entries: Vec<&str> = plan(&document, &Place::Combined.view())
        .stack
        .iter()
        .map(|entry| match entry {
            StackEntry::Band { .. } => "band",
            StackEntry::GroupBegin { .. } => "begin",
            StackEntry::GroupEnd { .. } => "end",
            _ => "other",
        })
        .collect();
    assert_eq!(
        entries,
        ["begin", "begin", "begin", "begin", "band", "end", "end", "end", "end", "band", "band"]
    );
    // A group cannot go inside itself: it stays where groups allow.
    document.place_layer(outermost, 1, groups.last().copied());
    assert!(document.ancestors(outermost).is_empty());
}

/// The stack a view draws, as words: each layer's name, and "begin" and
/// "end" with a group's name.
fn drawn(document: &Document, view: &View) -> Vec<String> {
    let name = |id: &Uuid| {
        document
            .layers()
            .iter()
            .find(|layer| layer.id == *id)
            .map_or("gone".to_string(), |layer| layer.name.clone())
    };
    plan(document, view)
        .stack
        .iter()
        .map(|entry| match entry {
            StackEntry::Band { layer, .. }
            | StackEntry::Adjustment { layer }
            | StackEntry::Made { layer, .. } => name(layer),
            StackEntry::GroupBegin { group } => format!("begin {}", name(group)),
            StackEntry::GroupEnd { group } => format!("end {}", name(group)),
        })
        .collect()
}

/// Red, green and blue, with blue in a group S, and S and green in a group
/// G: G = [S = [blue], green], then red on top. Returns the document, the
/// band layers' ids as first stored (blue, green, red), S and G.
fn nested_groups() -> (Document, [Uuid; 3], Uuid, Uuid) {
    let mut document = document(&["red", "green", "blue"]);
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    let (blue, green, red) = (ids[0], ids[1], ids[2]);
    let inner = document.group_layer(blue).unwrap();
    let outer = document.group_layer(inner).unwrap();
    document.layer_mut(inner).unwrap().name = "S".into();
    document.layer_mut(outer).unwrap().name = "G".into();
    let at = document.block_of(outer).map(|block| *block.end()).unwrap();
    assert!(document.place_layer(green, at, Some(outer)));
    assert_eq!(
        stack_of(&document),
        [
            "B as blue in group",
            "S in group",
            "G as green in group",
            "G",
            "R as red"
        ]
    );
    (document, [blue, green, red], inner, outer)
}

fn members_up_to(id: Uuid) -> View {
    View {
        subject: Subject::MembersUpTo(id),
        up_to: UpTo::EndOf(StageKind::Combine),
        stretch: DisplayStretch::Document,
        own_until: None,
    }
}

#[test]
fn members_up_to_a_group_draw_the_groups_among_them() {
    let (document, [_, green, _], inner, _) = nested_groups();
    // What is beneath a layer above S in G: S blends its member on its own.
    // G, which they are all inside, is left out.
    assert_eq!(
        drawn(&document, &members_up_to(inner)),
        ["begin S", "B as blue", "end S"]
    );
    assert_eq!(
        drawn(&document, &members_up_to(green)),
        ["begin S", "B as blue", "end S", "G as green"]
    );
}

#[test]
fn a_group_with_nothing_that_shows_pixels_is_not_drawn() {
    let mut document = document(&["red", "green", "blue"]);
    // An empty group on top, and a group holding only an adjustment.
    let empty = LayerRecord::new("Empty", LayerSource::Group);
    document.insert_layer(usize::MAX, empty).unwrap();
    // A layer clipped to the empty group shows nothing, as one clipped to
    // an empty layer does.
    let mut clipped =
        LayerRecord::new("Red over nothing", LayerSource::Band { band: "red".into() });
    clipped.clipped = true;
    document.insert_layer(usize::MAX, clipped).unwrap();
    let exposure = adjustment("Exposure");
    let exposure_id = exposure.id;
    document.insert_layer(usize::MAX, exposure).unwrap();
    let holder = document.group_layer(exposure_id).unwrap();
    assert_eq!(
        drawn(&document, &Place::Combined.view()),
        ["B as blue", "G as green", "R as red"]
    );
    // A group whose layers pass through is drawn as its layers: the
    // adjustment changes the layers beneath it.
    document.layer_mut(holder).unwrap().pass_through = true;
    assert_eq!(
        drawn(&document, &Place::Combined.view()),
        ["B as blue", "G as green", "R as red", "Exposure"]
    );
}

#[test]
fn an_adjustment_added_above_a_member_stays_in_its_group() {
    let (mut document, [blue, _, _], inner, outer) = nested_groups();
    let above_member = adjustment("Curves");
    let curves = above_member.id;
    document
        .insert_layer_above(Some(blue), above_member)
        .unwrap();
    // Above a group: in the group around it.
    let above_group = adjustment("Exposure");
    let exposure = above_group.id;
    document
        .insert_layer_above(Some(inner), above_group)
        .unwrap();
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    let at = |id: Uuid| ids.iter().position(|other| *other == id).unwrap();
    assert_eq!(at(curves), at(blue) + 1);
    assert_eq!(document.ancestors(curves), [outer, inner]);
    assert_eq!(at(exposure), at(inner) + 1);
    assert_eq!(document.ancestors(exposure), [outer]);
    // With no layer, on top of the stack.
    let top = adjustment("Saturation");
    let saturation = top.id;
    document.insert_layer_above(None, top).unwrap();
    assert_eq!(document.layers().last().unwrap().id, saturation);
    assert!(document.ancestors(saturation).is_empty());
}

#[test]
fn a_nested_groups_own_adjustment_becomes_a_layer_in_the_group_around_it() {
    let (mut document, _, inner, outer) = nested_groups();
    let step = StepRecord::new(StepKind::Operation {
        operation: "Exposure".to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({ "amount": 0.7 }),
    });
    let id = step.id;
    document.insert_layer_step(inner, step).unwrap();
    let layer = document.detach_adjustment(id).unwrap();
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    let at = |id: Uuid| ids.iter().position(|other| *other == id).unwrap();
    // Right above S, still in G: the layers above S moved up by one.
    assert_eq!(at(layer), at(inner) + 1);
    assert_eq!(document.ancestors(layer), [outer]);
}

#[test]
fn a_layer_leaving_a_removed_shared_mask_keeps_the_mask_painted_on_it() {
    let mut document = document(&["red", "green", "blue"]);
    let red = document.layers()[2].id;
    let stroke = Stroke {
        points: vec![[5.0, 5.0]],
        radius: 3.0,
        hardness: 0.5,
        mode: StrokeMode::Add,
        opacity: None,
    };
    document.paint_layer_mask(red, stroke).unwrap();
    let mask = document.add_mask(SharedMask::new(names(&["red"])));
    assert!(document.set_layer_shared_mask(red, Some((mask, false))));
    assert!(document.layers()[2].painted_too.is_some());
    assert!(document.remove_mask(mask).is_some());
    let layer = &document.layers()[2];
    assert!(matches!(layer.mask, Some(MaskRecord::Painted(_))));
    assert!(layer.painted_too.is_none());
}

#[test]
fn before_a_group_is_the_stack_beneath_its_deepest_members() {
    let (document, _, _, outer) = nested_groups();
    let whole = Place::Layer {
        layer: outer,
        alone: false,
    };
    // Nothing is beneath G's members, however deep.
    assert_eq!(whole.before(&document), whole);
    // Before red, above G, is G.
    let red = document.layers().last().unwrap().id;
    let top = Place::Layer {
        layer: red,
        alone: false,
    };
    assert_eq!(top.before(&document), whole);
    // With red beneath G, before G is red.
    let mut lower = document.clone();
    assert!(lower.place_layer(red, 0, None));
    assert_eq!(
        whole.before(&lower),
        Place::Layer {
            layer: red,
            alone: false
        }
    );
}

#[test]
fn a_group_dropped_among_its_own_members_stays_where_it_is() {
    let (mut document, [blue, _, _], inner, outer) = nested_groups();
    let before = document.clone();
    // S placed into itself, or G among S's members, is refused.
    assert!(!document.place_layer(inner, 0, Some(inner)));
    let at = document
        .layers()
        .iter()
        .position(|layer| layer.id == blue)
        .unwrap();
    assert!(!document.place_layer(outer, at + 1, Some(inner)));
    assert_eq!(document, before);
    assert_eq!(document.ancestors(inner), [outer]);
}

fn dab_at(x: f32, mode: StrokeMode, opacity: Option<f32>) -> Stroke {
    Stroke {
        points: vec![[x, 10.0], [x + 20.0, 10.0]],
        radius: 4.0,
        hardness: 0.5,
        mode,
        opacity,
    }
}

#[test]
fn every_layer_a_mask_limits_has_a_row_named_for_what_limits_it() {
    let mut document = document(&["red", "green", "blue"]);
    // Bottom first.
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    let name = |document: &Document, id: Uuid| {
        document
            .layers()
            .iter()
            .find(|layer| layer.id == id)
            .unwrap()
            .name
            .clone()
    };
    let (bottom, middle, top) = (
        name(&document, ids[0]),
        name(&document, ids[1]),
        name(&document, ids[2]),
    );
    // No masks, nothing clipped: nothing to list.
    assert!(layer_masks(&document).is_empty());
    assert_eq!(LayerMask::of(&document, ids[0]), None);

    // A painted mask on the bottom layer.
    document
        .paint_layer_mask(ids[0], dab_at(10.0, StrokeMode::Add, Some(0.4)))
        .unwrap();
    document
        .paint_layer_mask(ids[0], dab_at(40.0, StrokeMode::Add, None))
        .unwrap();
    document.set_mask_blur(ids[0], 4.0);
    let listed = layer_masks(&document);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].layer, ids[0]);
    assert_eq!(listed[0].title(), format!("{bottom}'s mask"));
    assert_eq!(listed[0].made_of(), ["2 strokes painted, blur 4 px"]);

    // The layer above clipped to it: its row says whose mask clips it.
    document.layer_mut(ids[1]).unwrap().clipped = true;
    let listed = layer_masks(&document);
    // Top of the stack first.
    assert_eq!(
        listed.iter().map(|mask| mask.layer).collect::<Vec<_>>(),
        [ids[1], ids[0]]
    );
    assert_eq!(listed[0].title(), format!("{middle}, clipped to {bottom}"));
    assert_eq!(
        listed[0].made_of(),
        [format!(
            "inside {bottom}'s mask (2 strokes painted, blur 4 px)"
        )]
    );
    // With a mask of its own as well, both are named.
    document
        .paint_layer_mask(ids[1], dab_at(10.0, StrokeMode::Add, None))
        .unwrap();
    let own = LayerMask::of(&document, ids[1]).unwrap();
    assert_eq!(own.title(), format!("{middle}'s mask, clipped to {bottom}"));
    assert_eq!(own.made_of().len(), 2);
    assert_eq!(own.made_of()[0], "1 stroke painted");

    // Clipped to a layer with no mask, it applies everywhere, and the row
    // says so. The top layer is clipped to the bottom one too: the nearest
    // layer beneath it that is not clipped.
    document.layer_mut(ids[0]).unwrap().mask = None;
    document.layer_mut(ids[2]).unwrap().clipped = true;
    let clipped = LayerMask::of(&document, ids[2]).unwrap();
    assert_eq!(clipped.clip.as_ref().unwrap().base, ids[0]);
    assert_eq!(
        clipped.made_of(),
        [format!(
            "{bottom} has no mask, so the clip lets {top} apply everywhere"
        )]
    );
    assert_eq!(
        clipped.legend(),
        Some(format!("{bottom} has no mask, so {top} applies everywhere"))
    );
    // The middle layer is clipped to it as well, and its own mask still
    // limits it: its row does not say it applies everywhere.
    let own = LayerMask::of(&document, ids[1]).unwrap();
    assert_eq!(
        own.made_of()[1],
        format!("{bottom} has no mask, so the clip limits {middle} no further")
    );
    assert_eq!(own.legend(), None);
    // Clipped to a hidden layer, it does not show at all.
    document.layer_mut(ids[0]).unwrap().visible = false;
    assert_eq!(
        LayerMask::of(&document, ids[2]).unwrap().legend(),
        Some(format!("{bottom} is hidden, so {top} does not show"))
    );
    assert_eq!(
        LayerMask::of(&document, ids[2]).unwrap().made_of(),
        [format!("{bottom} is hidden, so {top} does not show")]
    );
    document.layer_mut(ids[0]).unwrap().visible = true;

    // A range of brightness is a mask of the layer's own, and is not what
    // a layer clipped to it takes.
    document.layer_mut(ids[0]).unwrap().mask = Some(MaskRecord::Range {
        low: 0.2,
        high: 0.8,
        feather: 0.1,
    });
    assert_eq!(
        LayerMask::of(&document, ids[0]).unwrap().made_of(),
        ["a range of brightness"]
    );
    assert!(LayerMask::of(&document, ids[2])
        .unwrap()
        .clip
        .unwrap()
        .parts
        .is_empty());
    // An adjustment has no pixels to clip.
    let mut exposure = adjustment("Exposure");
    exposure.clipped = true;
    let id = exposure.id;
    document.insert_layer(usize::MAX, exposure).unwrap();
    assert_eq!(LayerMask::of(&document, id), None);
}

#[test]
fn a_layers_mask_is_a_row_with_a_place_of_its_own() {
    let mut document = document(&["red", "green", "blue"]);
    let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    document
        .paint_layer_mask(ids[0], dab_at(10.0, StrokeMode::Add, None))
        .unwrap();
    document.layer_mut(ids[1]).unwrap().clipped = true;
    let row = Row::LayerMask(ids[1]);
    let place = row.place(false);
    assert_eq!(place, Place::LayerMask(ids[1]));
    // The names a saved pin and the control socket use.
    assert_eq!(
        serde_json::to_value(&row).unwrap(),
        serde_json::json!({ "layer_mask": ids[1] })
    );
    assert_eq!(
        serde_json::to_value(&place).unwrap(),
        serde_json::json!({ "layer_mask": ids[1] })
    );
    assert_eq!(
        serde_json::to_value(Row::Mask(ids[1])).unwrap(),
        serde_json::json!({ "mask": ids[1] })
    );
    // The view draws no layer of the stack: the canvas draws white behind
    // the mask.
    let view = place.view();
    assert_eq!(view.subject, Subject::LayerMask(ids[1]));
    let planned = plan(&document, &view);
    assert!(planned.stack.is_empty() && planned.channels.is_empty());
    // Every input is listed, for a shared mask behind the layer.
    assert_eq!(planned.inputs.len(), 3);
    // A mask has nothing before it to compare with.
    assert_eq!(place.before(&document), place);
    let label = place.label(&document);
    assert!(label.starts_with("Mask: "), "{label}");
    assert!(label.contains("clipped to"), "{label}");
    assert!(!label.contains("white"), "{label}");
    // A layer that nothing limits says so.
    assert!(Place::LayerMask(ids[2])
        .label(&document)
        .contains("it applies everywhere"));
}

/// Every row the tree lists is a place the document has, and a place of a
/// step, a layer, a mask or an input the document lacks is told apart, so
/// no one renders another picture for it.
#[test]
fn a_place_whose_row_is_gone_is_told_apart() {
    let mut document = document(&["ha", "oiii", "sii"]);
    let mask = document.add_mask(SharedMask::new(names(&["ha"])));
    let layer = document.layers()[0].id;
    let own = StepRecord::new(StepKind::Operation {
        operation: "Curves".to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({}),
    });
    let own_id = own.id;
    document.insert_layer_step(layer, own).unwrap();
    let finish = StepRecord::new(StepKind::Operation {
        operation: "Curves".to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({}),
    });
    let finish_id = finish.id;
    let finish_layer = document.add_picture_step(finish);
    let folds = TreeFolds {
        open_inputs: document.channels().into_iter().collect(),
        stars_folded: false,
    };
    for listed in tree_rows(&document, &Row::Final, &folds) {
        for alone in [false, true] {
            let place = listed.row.place(alone);
            assert_eq!(place.gone(&document), None, "{place:?}");
        }
    }

    let nowhere = Uuid::new_v4();
    let ha = || "ha".to_string();
    let an_input_step = input_steps(&document, "ha")[0].id;
    let gone = [
        // A step of an input is not one of a layer's own.
        Place::LayerEdit {
            layer,
            after: Some(an_input_step),
        },
        Place::Input {
            channel: ha(),
            after: Some(nowhere),
        },
        // A step on the picture is not one of the input's.
        Place::Input {
            channel: ha(),
            after: Some(finish_id),
        },
        Place::Input {
            channel: "luminance".to_string(),
            after: None,
        },
        Place::InputResult("luminance".to_string()),
        Place::Layer {
            layer: nowhere,
            alone: false,
        },
        Place::Layer {
            layer: nowhere,
            alone: true,
        },
        Place::LayerEdit {
            layer: nowhere,
            after: None,
        },
        Place::LayerEdit {
            layer,
            after: Some(nowhere),
        },
        Place::LayerMask(nowhere),
        Place::Mask(nowhere),
    ];
    for place in gone {
        assert!(place.gone(&document).is_some(), "{place:?}");
    }
    // The same places of what the document has.
    for place in [
        Place::Layer {
            layer: finish_layer,
            alone: false,
        },
        Place::LayerEdit {
            layer,
            after: Some(own_id),
        },
        Place::LayerMask(layer),
        Place::Mask(mask),
        Place::Combined,
        Place::Final,
    ] {
        assert_eq!(place.gone(&document), None, "{place:?}");
    }
    // Once the step's layer is removed its place is gone.
    document.remove_layer(finish_layer);
    assert!(Place::Layer {
        layer: finish_layer,
        alone: false
    }
    .gone(&document)
    .is_some());
}

/// An adjustment moves between one layer, a group, the layers beneath it
/// in a group and every layer beneath it in the stack, and keeps its id
/// and settings on the way.
#[test]
fn an_adjustment_applies_to_a_layer_a_group_or_the_stack() {
    let (mut document, [blue, _, red], inner, outer) = nested_groups();
    let step = StepRecord::new(StepKind::Operation {
        operation: "Exposure".to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({ "amount": 0.7 }),
    });
    let id = step.id;
    document.insert_layer_step(blue, step).unwrap();
    assert_eq!(document.step_scope(id), Some(StepScope::Own(blue)));
    let at = |document: &Document, id: Uuid| {
        document
            .layers()
            .iter()
            .position(|layer| layer.id == id)
            .unwrap()
    };

    // All of S: S's own step.
    assert_eq!(
        document.set_step_scope(id, StepScope::Own(inner)).unwrap(),
        inner
    );
    assert_eq!(document.step_scope(id), Some(StepScope::Own(inner)));
    assert!(document.layers()[at(&document, blue)].steps.is_empty());

    // The layers beneath it in S: a layer at the top of S's members.
    let holder = document
        .set_step_scope(id, StepScope::Beneath(Some(inner)))
        .unwrap();
    assert_eq!(
        document.step_scope(id),
        Some(StepScope::Beneath(Some(inner)))
    );
    assert_eq!(document.ancestors(holder), [outer, inner]);
    assert_eq!(at(&document, holder) + 1, at(&document, inner));

    // The layers beneath it in G: at the top of G's members.
    let holder = document
        .set_step_scope(id, StepScope::Beneath(Some(outer)))
        .unwrap();
    assert_eq!(document.ancestors(holder), [outer]);
    assert_eq!(at(&document, holder) + 1, at(&document, outer));

    // Every layer beneath it: out of the groups, right above G.
    let holder = document
        .set_step_scope(id, StepScope::Beneath(None))
        .unwrap();
    assert_eq!(document.step_scope(id), Some(StepScope::Beneath(None)));
    assert!(document.ancestors(holder).is_empty());
    assert_eq!(at(&document, holder), at(&document, outer) + 1);
    assert!(at(&document, holder) < at(&document, red));

    // Red alone, with the same id and settings.
    assert_eq!(
        document.set_step_scope(id, StepScope::Own(red)).unwrap(),
        red
    );
    let (_, own) = document.step(id).unwrap();
    assert!(matches!(&own.kind, StepKind::Operation { settings, .. } if settings["amount"] == 0.7));
    assert_eq!(document.layers().len(), 5);

    // A step that reads more than a pixel can be one layer's too: the
    // canvas draws it over that layer alone.
    let tone = StepRecord::new(StepKind::Operation {
        operation: "Tone".to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({}),
    });
    let tone_id = tone.id;
    document
        .insert_layer_above(None, adjustment_layer(tone))
        .unwrap();
    document
        .set_step_scope(tone_id, StepScope::Own(red))
        .unwrap();
    assert_eq!(document.step_scope(tone_id), Some(StepScope::Own(red)));
}
