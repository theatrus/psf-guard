//! The tree's order on screen, the Stack row, and the input row that shows
//! the input after its steps.

use super::*;
use serde_json::{json, Value};
use uuid::Uuid;

fn document(channels: &[&str]) -> Document {
    let settings: Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
    document_from_color_setup("Default", &settings, channels).unwrap()
}

fn planned(document: &Document, place: &Place) -> (Vec<ChannelPlan>, bool) {
    let plan = plan(document, &place.view());
    (plan.channels, plan.combined)
}

fn without_input_steps(mut document: Document) -> Document {
    for stage in [StageKind::Linear, StageKind::Stretch] {
        let ids: Vec<Uuid> = document.stage(stage).steps.iter().map(|s| s.id).collect();
        for id in ids {
            document.remove_step(id);
        }
    }
    document
}

#[test]
fn an_inputs_own_row_shows_it_after_its_steps_and_the_stack_row_before_any() {
    let document = document(&["ha", "oiii", "sii"]);
    let steps = input_steps(&document, "ha");
    assert!(!steps.is_empty());

    let result = Row::Input("ha".to_string()).place(false);
    assert_eq!(result, Place::InputResult("ha".to_string()));
    let stack = Row::InputStack("ha".to_string()).place(false);
    assert_eq!(
        stack,
        Place::Input {
            channel: "ha".to_string(),
            after: None
        }
    );
    assert!(result.is_input() && stack.is_input());

    // The result is the input after its last step.
    let last = Place::Input {
        channel: "ha".to_string(),
        after: Some(steps.last().unwrap().id),
    };
    assert_eq!(planned(&document, &result), planned(&document, &last));
    let (channels, combined) = planned(&document, &result);
    assert!(!combined);
    assert!(matches!(channels[0].stretch, PlannedStretch::Document(_)));
    assert!(!channels[0].linear.is_empty() || channels[0].background.is_some());

    // The stack has no step applied, and is drawn with the view stretch.
    let (channels, _) = planned(&document, &stack);
    assert!(channels[0].linear.is_empty() && channels[0].background.is_none());
    assert_eq!(channels[0].stretch, PlannedStretch::Preview);

    assert_eq!(result.label(&document), "Ha · after its steps");
    assert_eq!(
        stack.label(&document),
        "Ha · as stacked · view stretch, not saved"
    );
    // Before an input's steps is its stack, and the stack has nothing
    // before it.
    assert_eq!(result.before(&document), stack);
    assert_eq!(stack.before(&document), stack);
    assert_eq!(
        panes(Split::BeforeAndAfter, &result, &document),
        [stack, result, Place::Final]
    );
}

#[test]
fn a_step_that_is_off_is_left_out_of_what_the_layers_receive() {
    let mut document = document(&["ha", "oiii", "sii"]);
    let result = Place::InputResult("ha".to_string());
    let stretch = input_steps(&document, "ha")
        .into_iter()
        .map(|step| step.id)
        .find(|id| document.step(*id).unwrap().1.kind.name() == flow_operations::STRETCH)
        .unwrap();
    document.set_step_enabled(stretch, false);
    let (channels, _) = planned(&document, &result);
    assert_eq!(channels[0].stretch, PlannedStretch::Preview);
}

#[test]
fn an_input_with_no_steps_shows_one_picture_for_both_rows() {
    let document = without_input_steps(document(&["ha", "oiii", "sii"]));
    assert!(input_steps(&document, "oiii").is_empty());
    let result = Row::Input("oiii".to_string()).place(false);
    let stack = Row::InputStack("oiii".to_string()).place(false);
    assert_eq!(planned(&document, &result), planned(&document, &stack));
    assert_eq!(
        result.label(&document),
        "OIII · as stacked, no steps · view stretch, not saved"
    );
}

#[test]
fn the_stars_of_an_input_are_a_group_with_the_stars_taken_out_at_its_foot() {
    let document = document(&["ha", "oiii", "sii", "ha@stars"]);
    let result = Row::Input("ha@stars".to_string()).place(false);
    let stack = Row::InputStack("ha@stars".to_string()).place(false);
    // The stars are stretched as their input is once its steps have run,
    // and are drawn with the view stretch as the tool took them out.
    let (after, _) = planned(&document, &result);
    assert_eq!(after[0].channel, "ha@stars");
    assert!(matches!(after[0].stretch, PlannedStretch::Document(_)));
    let (taken_out, _) = planned(&document, &stack);
    assert_eq!(taken_out[0].stretch, PlannedStretch::Preview);
    assert_eq!(result.label(&document), "Ha stars · after its steps");
    // The bottom row of each group says what it is.
    assert_eq!(stack_label("ha"), "Stack");
    assert_eq!(stack_label("ha@stars"), "Stars from Ha");
    assert_eq!(stack_label("oiii@line"), "Line from OIII");
}

/// A part a star removal kept apart from the stars is an input with a
/// group of its own, named for the part, and is drawn with a stretch of
/// the document's, as the stars are.
#[test]
fn a_part_kept_apart_from_the_stars_is_an_input_named_for_the_part() {
    let document = document(&["ha", "oiii", "sii", "ha@stars", "ha@halos", "ha@galaxies"]);
    let result = Row::Input("ha@halos".to_string()).place(false);
    let (after, _) = planned(&document, &result);
    assert_eq!(after[0].channel, "ha@halos");
    assert!(matches!(after[0].stretch, PlannedStretch::Document(_)));
    assert_eq!(result.label(&document), "Ha halos · after its steps");
    assert_eq!(document.input_label("ha@galaxies"), "Ha galaxies");
    assert_eq!(stack_label("ha@halos"), "Halos from Ha");
    assert_eq!(stack_label("ha@spikes"), "Spikes from Ha");
    assert_eq!(
        document.input_stack_label("ha@galaxies"),
        "Galaxies from Ha"
    );
    assert_eq!(
        crate::studio::stack_words(&document, "ha@halos"),
        "as the star removal took them out of Ha"
    );
}

#[test]
fn a_selection_stored_before_the_stack_row_still_resolves() {
    // A selection saved as an input's row reads as the head of its group,
    // which now shows the input after its steps.
    let stored: Row = serde_json::from_value(json!({ "input": "ha" })).unwrap();
    assert_eq!(stored, Row::Input("ha".to_string()));
    assert_eq!(stored.place(false), Place::InputResult("ha".to_string()));
    // A pane pinned to an input as stacked keeps showing the stack.
    let pinned: Place =
        serde_json::from_value(json!({ "input": { "channel": "ha", "after": null } })).unwrap();
    assert_eq!(pinned, Row::InputStack("ha".to_string()).place(false));
    // The names the control socket uses for the new row and place.
    assert_eq!(
        serde_json::to_value(Row::InputStack("ha".to_string())).unwrap(),
        json!({ "input_stack": "ha" })
    );
    assert_eq!(
        serde_json::to_value(Place::InputResult("ha".to_string())).unwrap(),
        json!({ "input_result": "ha" })
    );
    assert_eq!(Row::InputStack("ha".to_string()).input(), Some("ha"));
    assert_eq!(Row::Final.input(), None);
}

/// The tree's rows as short words, top of the screen first.
fn listed(document: &Document, selected: &Row, folds: &TreeFolds) -> Vec<String> {
    let step = |id: &Uuid| document.step(*id).unwrap().1.kind.name().to_string();
    let layer = |id: &Uuid| {
        let layers = document.layers();
        layers.iter().find(|l| l.id == *id).unwrap().name.clone()
    };
    tree_rows(document, selected, folds)
        .into_iter()
        .map(|listed| match &listed.row {
            Row::Final => "Final".to_string(),
            Row::Combined => "Combined".to_string(),
            Row::Layer(id) => layer(id),
            Row::LayerStep { step: id, .. } => format!("  {}", step(id)),
            Row::Mask(_) => "mask".to_string(),
            Row::LayerMask(id) => format!("mask of {}", layer(id)),
            Row::Input(channel) => channel.clone(),
            Row::InputStep { step: id, .. } => format!("  {}", step(id)),
            Row::InputStack(channel) => format!("  stack of {channel}"),
            Row::InputGroup { band, .. } => format!("group {band}"),
        })
        .collect()
}

#[test]
fn the_tree_reads_bottom_to_top_with_the_final_picture_on_top() {
    let mut document = document(&["ha", "oiii", "sii", "ha@stars"]);
    let layers: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    let own = |name: &str| {
        StepRecord::new(StepKind::Operation {
            operation: name.to_string(),
            accepts: crate::image_steps::Accepts::Display,
            settings: json!({}),
        })
    };
    // Two edits of the bottom layer and two steps on the picture, each
    // pair in the order it runs.
    document
        .insert_layer_step(layers[0], own("Curves"))
        .unwrap();
    document
        .insert_layer_step(layers[0], own("Tone and color"))
        .unwrap();
    for name in ["Curves", "Tone and color"] {
        document.add_picture_step(own(name));
    }
    document
        .paint_layer_mask(
            layers[1],
            Stroke {
                points: vec![[10.0, 10.0], [30.0, 10.0]],
                radius: 4.0,
                hardness: 0.5,
                mode: StrokeMode::Add,
                opacity: None,
            },
        )
        .unwrap();

    let folds = TreeFolds::default();
    let rows = listed(&document, &Row::Final, &folds);
    let names: Vec<String> = document
        .layers()
        .iter()
        .rev()
        .map(|layer| layer.name.clone())
        .collect();
    // A step on the picture is a layer: the last added is on top.
    let mut expected = vec!["Final".to_string()];
    assert_eq!(names[..2], ["Tone and color", "Curves"]);
    for name in &names {
        expected.push(name.clone());
        if *name == document.layers()[0].name {
            expected.push("  Tone and color".to_string());
            expected.push("  Curves".to_string());
        }
    }
    expected.push(format!("mask of {}", document.layers()[1].name));
    // The stars' part is open and above the inputs it is taken from; the
    // inputs are folded until one is opened.
    // Ha, OIII and SII are the lines' group, nested under its row in the
    // group's order.
    expected.extend(["ha@stars", "group lines", "sii", "ha", "oiii"].map(str::to_string));
    assert_eq!(rows, expected);

    // The parts come in one order.
    let sections: Vec<TreeSection> = {
        let mut sections: Vec<TreeSection> = tree_rows(&document, &Row::Final, &folds)
            .into_iter()
            .map(|row| row.section)
            .collect();
        sections.dedup();
        sections
    };
    assert_eq!(
        sections,
        [
            TreeSection::Picture,
            TreeSection::Layers,
            TreeSection::Masks,
            TreeSection::Stars,
            TreeSection::Inputs
        ]
    );
}

#[test]
fn an_open_input_lists_its_steps_last_first_above_its_stack() {
    let document = document(&["ha", "oiii", "sii"]);
    let mut folds = TreeFolds::default();
    folds.toggle_input("oiii");
    let rows = tree_rows(&document, &Row::Final, &folds);
    let group: Vec<&Row> = rows
        .iter()
        .map(|listed| &listed.row)
        .filter(|row| row.input() == Some("oiii"))
        .collect();
    let mut expected = vec![Row::Input("oiii".to_string())];
    // `input_steps` is in the order the steps run; the tree turns it over.
    expected.extend(
        input_steps(&document, "oiii")
            .into_iter()
            .rev()
            .map(|step| Row::InputStep {
                channel: "oiii".to_string(),
                step: step.id,
            }),
    );
    expected.push(Row::InputStack("oiii".to_string()));
    assert_eq!(group, expected.iter().collect::<Vec<_>>());
    // The Stretch runs after the Linear steps, so it is listed above them.
    let names: Vec<&str> = group[1..group.len() - 1]
        .iter()
        .map(|row| match row {
            Row::InputStep { step, .. } => document.step(*step).unwrap().1.kind.name(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(names.first(), Some(&flow_operations::STRETCH));

    // The other inputs stay folded: one row each.
    let ha: Vec<&TreeRow> = rows
        .iter()
        .filter(|listed| listed.row.input() == Some("ha"))
        .collect();
    assert_eq!(ha.len(), 1);
    // A selected row of an input opens the input, and folding it again
    // waits until the selection leaves.
    folds.toggle_input("oiii");
    let selected = Row::InputStack("ha".to_string());
    let rows = tree_rows(&document, &selected, &folds);
    assert!(rows.iter().any(|listed| listed.row == selected));
    assert!(!rows
        .iter()
        .any(|listed| listed.row == Row::InputStack("oiii".to_string())));
}

#[test]
fn the_stars_part_starts_open_and_stays_folded_once_folded() {
    let document = document(&["ha", "oiii", "sii", "ha@stars"]);
    let stars = |folds: &TreeFolds| {
        tree_rows(&document, &Row::Final, folds)
            .into_iter()
            .filter(|row| row.section == TreeSection::Stars)
            .count()
    };
    let mut folds = TreeFolds::default();
    assert_eq!(stars(&folds), 1);
    folds.stars_folded = true;
    assert_eq!(stars(&folds), 0);
}

/// The selected row is always listed: with a row of the stars selected,
/// the Stars part is listed although a person folded it, as an input with
/// a selected row stays open.
#[test]
fn the_stars_part_stays_open_while_a_row_of_it_is_selected() {
    let document = document(&["ha", "oiii", "sii", "ha@stars"]);
    let folds = TreeFolds {
        stars_folded: true,
        ..TreeFolds::default()
    };
    for selected in [
        Row::Input("ha@stars".to_string()),
        Row::InputStack("ha@stars".to_string()),
    ] {
        assert!(!folds.stars_are_folded(&selected));
        let rows = tree_rows(&document, &selected, &folds);
        assert!(
            rows.iter()
                .any(|listed| listed.section == TreeSection::Stars && listed.row == selected),
            "{selected:?} is not listed"
        );
    }
    // A selected row of an input leaves the part folded.
    let selected = Row::InputStack("ha".to_string());
    assert!(folds.stars_are_folded(&selected));
    assert!(tree_rows(&document, &selected, &folds)
        .iter()
        .all(|listed| listed.section != TreeSection::Stars));
}
