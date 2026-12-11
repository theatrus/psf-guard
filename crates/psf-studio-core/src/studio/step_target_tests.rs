//! Adding a step to a target, and listing and choosing where it applies,
//! with the same calls for the inputs and for the layer stack.

use super::*;
use crate::image_steps::Accepts;
use serde_json::json;
use uuid::Uuid;

fn operation(name: &str, accepts: Accepts) -> StepRecord {
    StepRecord::new(StepKind::Operation {
        operation: name.to_string(),
        accepts,
        settings: json!({}),
    })
}

fn document() -> Document {
    document_from_color_setup(
        "Targets",
        &json!({}),
        &["red", "green", "blue", "ha", "red@stars", "green@stars"],
    )
    .unwrap()
}

fn listed(document: &Document, input: &str, step: Uuid) -> Option<usize> {
    input_steps(document, input)
        .iter()
        .position(|listed| listed.id == step)
}

/// A new step of the inputs takes the target's band and goes where a step
/// of its kind goes: an adjustment last among the steps of every input it
/// reaches, a tool among the Linear steps, a deconvolution before them.
#[test]
fn a_step_added_to_inputs_goes_where_its_kind_goes() {
    let mut document = document();
    let hand = InHand::input("green");
    let curves = operation("Curves", Accepts::Display);
    let id = curves.id;
    let row = document
        .add_step(&StepTarget::InputGroup("rgb".to_string()), curves, &hand)
        .unwrap();
    assert_eq!(
        row,
        Row::InputStep {
            channel: "green".to_string(),
            step: id
        }
    );
    assert_eq!(document.step(id).unwrap().1.band.as_deref(), Some("rgb"));
    for input in ["red", "green", "blue"] {
        let steps = input_steps(&document, input);
        assert_eq!(
            listed(&document, input, id),
            Some(steps.len() - 1),
            "{input}"
        );
    }
    assert_eq!(listed(&document, "ha", id), None);
    assert_eq!(
        document.step_target(id),
        Some(StepTarget::InputGroup("rgb".to_string()))
    );

    // A tool for every input is a Linear step; a deconvolution of one
    // input runs before it.
    let tool = tool_step(json!({ "provider": "nxt" }));
    let tool_id = tool.id;
    document
        .add_step(&StepTarget::EveryInput, tool, &InHand::default())
        .unwrap();
    let deconvolution = operation(flow_operations::DECONVOLUTION, Accepts::Linear);
    let deconvolution_id = deconvolution.id;
    document
        .add_step(
            &StepTarget::Input("ha".to_string()),
            deconvolution,
            &InHand::input("ha"),
        )
        .unwrap();
    let linear = &document.stage(StageKind::Linear).steps;
    let at = |id: Uuid| linear.iter().position(|step| step.id == id).unwrap();
    assert!(at(deconvolution_id) < at(tool_id));
    assert_eq!(document.step(tool_id).unwrap().1.band, None);
    assert_eq!(document.step_target(tool_id), Some(StepTarget::EveryInput));
}

/// The same call adds a layer's own step, an adjustment layer above the
/// layer in hand, or a step on top of every layer.
#[test]
fn a_step_added_to_layers_is_own_or_a_layer_of_the_stack() {
    let mut document = document();
    let layer = document.layers()[0].id;
    let own = operation("Exposure", Accepts::Display);
    let own_id = own.id;
    assert_eq!(
        document
            .add_step(&StepTarget::Own(layer), own, &InHand::default())
            .unwrap(),
        Row::LayerStep {
            layer,
            step: own_id
        }
    );
    assert_eq!(document.step_target(own_id), Some(StepTarget::Own(layer)));

    let above = operation("Curves", Accepts::Display);
    let above_id = above.id;
    let Row::Layer(holder) = document
        .add_step(
            &StepTarget::Beneath(None),
            above,
            &InHand::layer(Some(layer)),
        )
        .unwrap()
    else {
        panic!("an adjustment layer");
    };
    let layers = document.layers();
    let at = |id: Uuid| layers.iter().position(|other| other.id == id).unwrap();
    assert_eq!(at(holder), at(layer) + 1);
    assert_eq!(
        document.step_target(above_id),
        Some(StepTarget::Beneath(layers[at(layer)].group))
    );

    let top = operation("Saturation", Accepts::Display);
    let Row::Layer(top) = document
        .add_step(&StepTarget::Beneath(None), top, &InHand::default())
        .unwrap()
    else {
        panic!("an adjustment layer");
    };
    assert_eq!(document.layers().last().unwrap().id, top);
}

/// One list of choices, with labels, for a step of the inputs and for a
/// step in the layer stack; choosing one moves the step and says which row
/// shows it.
#[test]
fn the_places_a_step_can_apply_are_listed_and_chosen_one_way() {
    let mut document = document();
    let curves = operation("Curves", Accepts::Display);
    let id = curves.id;
    document
        .add_step(
            &StepTarget::Input("red".to_string()),
            curves,
            &InHand::input("red"),
        )
        .unwrap();
    let labels = |document: &Document, input: Option<&str>| -> Vec<(String, bool)> {
        document
            .step_targets(id, input)
            .into_iter()
            .map(|choice| (choice.label, choice.on))
            .collect()
    };
    assert_eq!(
        labels(&document, Some("red")),
        [
            ("R only".to_string(), true),
            ("All of R, G, B".to_string(), false),
            ("Every input".to_string(), false)
        ]
    );
    let row = document
        .set_step_target(id, Some("red"), &StepTarget::EveryInput)
        .unwrap();
    assert_eq!(
        row,
        Row::InputStep {
            channel: "red".to_string(),
            step: id
        }
    );
    assert!(labels(&document, Some("red"))[2].1);

    // In the layer stack.
    let layer = document.layers()[0].clone();
    let own = operation("Exposure", Accepts::Display);
    let own_id = own.id;
    document
        .add_step(&StepTarget::Own(layer.id), own, &InHand::default())
        .unwrap();
    let choices = document.step_targets(own_id, None);
    assert_eq!(choices[0].label, format!("{} only", layer.name));
    assert!(choices[0].on);
    assert_eq!(choices.last().unwrap().label, "Everything beneath");
    let row = document
        .set_step_target(own_id, None, &StepTarget::Beneath(None))
        .unwrap();
    assert!(matches!(row, Row::Layer(_)));
    assert_eq!(
        document.step_target(own_id),
        Some(StepTarget::Beneath(None))
    );
}

/// A group of layers lists the adjustments of a group of inputs that are
/// drawn on it: those set to work on the inputs combined, while the group
/// of layers shows all of those inputs and nothing else.
#[test]
fn a_group_of_layers_lists_the_combined_steps_drawn_on_it() {
    let mut document = document();
    let curves = operation("Curves", Accepts::Display);
    let id = curves.id;
    document
        .add_step(
            &StepTarget::InputGroup("rgb".to_string()),
            curves,
            &InHand::input("red"),
        )
        .unwrap();
    // Red, green and blue in one group of layers, and H-alpha outside it.
    for layer in document
        .layers()
        .iter()
        .map(|layer| layer.id)
        .collect::<Vec<_>>()
    {
        document.remove_layer(layer);
    }
    let mut made = std::collections::BTreeMap::new();
    for band in ["red", "green", "blue", "ha"] {
        let layer = band_layer(
            band,
            0.0,
            0.0,
            BlendMode::Add,
            seiza_compose::space::OutputSpace::Rec2020,
        );
        made.insert(band, layer.id);
        document.insert_layer(usize::MAX, layer).unwrap();
    }
    let shows = |_: &Document, band: &str| made[band];
    let group = document.group_layer(shows(&document, "red")).unwrap();
    for band in ["green", "blue"] {
        let under = document
            .layers()
            .iter()
            .position(|layer| layer.id == group)
            .unwrap();
        assert!(document.place_layer(shows(&document, band), under, Some(group)));
    }
    assert_eq!(
        document.inputs_shown_together(group).as_deref(),
        Some("rgb")
    );
    // Each input on its own: nothing is drawn on the group.
    assert!(document.combined_steps_on(group).is_empty());
    assert!(document.set_step_combined(id, true));
    let on: Vec<(Uuid, String)> = document
        .combined_steps_on(group)
        .into_iter()
        .map(|(step, input)| (step.id, input))
        .collect();
    assert_eq!(on, [(id, "red".to_string())]);
    // Another layer in the group, and the inputs are no longer alone.
    let ha = shows(&document, "ha");
    let under = document
        .layers()
        .iter()
        .position(|layer| layer.id == group)
        .unwrap();
    assert!(document.place_layer(ha, under, Some(group)));
    assert!(document.combined_steps_on(group).is_empty());
}

/// A step is read as it applies through the document, whichever of its
/// step and its adjustment layer keeps its switch, opacity and mask.
#[test]
fn a_step_is_read_as_it_applies_wherever_it_is_kept() {
    let mut document = document();
    let layer = document.layers()[0].id;
    // A layer's own step keeps them itself.
    let own = operation("Exposure", Accepts::Display);
    let own_id = own.id;
    document
        .add_step(&StepTarget::Own(layer), own, &InHand::default())
        .unwrap();
    assert!(document.set_step_opacity(own_id, 0.4));
    assert!(document.set_step_enabled(own_id, false));
    let (_, applied) = document.step_as_applied(own_id).unwrap();
    assert_eq!((applied.enabled, applied.opacity), (false, 0.4));
    // An adjustment layer keeps them for the step it holds.
    let held = operation("Curves", Accepts::Display);
    let held_id = held.id;
    let Row::Layer(holder) = document
        .add_step(&StepTarget::Beneath(None), held, &InHand::default())
        .unwrap()
    else {
        panic!("an adjustment layer");
    };
    assert!(document.set_step_opacity(held_id, 0.25));
    assert!(document.set_step_enabled(held_id, false));
    let (_, applied) = document.step_as_applied(held_id).unwrap();
    assert_eq!((applied.enabled, applied.opacity), (false, 0.25));
    let layer = document
        .layers()
        .iter()
        .find(|layer| layer.id == holder)
        .unwrap();
    assert_eq!((layer.visible, layer.opacity), (false, 0.25));
    // Moved to be one layer's own, it keeps them itself and they hold.
    let first = document.layers()[0].id;
    document
        .set_step_target(held_id, None, &StepTarget::Own(first))
        .unwrap();
    let (_, moved) = document.step_as_applied(held_id).unwrap();
    assert_eq!(moved.opacity, 0.25);
}
