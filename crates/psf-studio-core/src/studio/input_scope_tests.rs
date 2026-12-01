//! What a step of the inputs applies to, and moving it among one input,
//! its group and every input.

use super::*;
use crate::image_steps::Accepts;
use serde_json::json;

fn source(band: &str) -> StepRecord {
    StepRecord::new(StepKind::Operation {
        operation: flow_operations::CHANNEL_STACK.to_string(),
        accepts: Accepts::Linear,
        settings: json!({}),
    })
    .for_band(band)
}

fn operation(name: &str, accepts: Accepts) -> StepRecord {
    StepRecord::new(StepKind::Operation {
        operation: name.to_string(),
        accepts,
        settings: json!({}),
    })
}

/// Red, green, blue and Ha, the stars a star removal took out of red,
/// green and blue, and a stretch of each input.
fn document() -> Document {
    let mut document = Document::new("Scopes");
    for band in [
        "red",
        "green",
        "blue",
        "ha",
        "red@stars",
        "green@stars",
        "blue@stars",
    ] {
        document
            .insert_step(StageKind::Sources, usize::MAX, source(band))
            .unwrap();
        if !band.contains('@') {
            let stretch = operation(flow_operations::STRETCH, Accepts::Linear).for_band(band);
            document
                .insert_step(StageKind::Stretch, usize::MAX, stretch)
                .unwrap();
        }
    }
    document
}

/// The ids of the steps `channel` lists.
fn listed(document: &Document, channel: &str) -> Vec<uuid::Uuid> {
    input_steps(document, channel)
        .into_iter()
        .map(|step| step.id)
        .collect()
}

#[test]
fn the_stars_of_a_color_group_are_a_group_of_their_own() {
    assert_eq!(
        input_group_of("green@stars"),
        Some((
            "rgb@stars".to_string(),
            vec![
                "red@stars".to_string(),
                "green@stars".to_string(),
                "blue@stars".to_string()
            ]
        ))
    );
    assert_eq!(input_group_of("oiii").unwrap().0, "lines");
    assert_eq!(input_group_of("ha@line"), None);
    assert!(is_input_group("rgb") && is_input_group("lines@stars"));
    assert!(!is_input_group("red") && !is_input_group("red@stars"));
}

#[test]
fn an_inputs_adjustment_applies_to_it_its_group_or_every_input() {
    let mut document = document();
    let exposure = operation("Exposure", Accepts::Display).for_band("red");
    let id = exposure.id;
    // An input's adjustment goes after its stretch, as Studio adds one.
    document
        .insert_step(StageKind::Stretch, 1, exposure)
        .unwrap();
    assert_eq!(
        document.input_scopes(id, "red"),
        [
            InputScope::Input("red".to_string()),
            InputScope::Group("rgb".to_string()),
            InputScope::Every,
        ]
    );
    assert_eq!(
        document.input_step_scope(id),
        Some(InputScope::Input("red".to_string()))
    );
    assert!(listed(&document, "red").contains(&id));
    assert!(!listed(&document, "green").contains(&id));

    // All of red, green and blue: each lists it after its own stretch.
    document
        .set_input_step_scope(id, "red", InputScope::Group("rgb".to_string()))
        .unwrap();
    for channel in ["red", "green", "blue"] {
        let steps = listed(&document, channel);
        assert_eq!(steps.last(), Some(&id), "{channel}");
    }
    assert!(!listed(&document, "ha").contains(&id));
    assert!(!listed(&document, "red@stars").contains(&id));
    assert_eq!(
        group_applies_to(&document, document.step(id).unwrap().1).as_deref(),
        Some("R, G, B")
    );

    // Every input, the stars a tool took out among them.
    document
        .set_input_step_scope(id, "red", InputScope::Every)
        .unwrap();
    assert_eq!(document.input_step_scope(id), Some(InputScope::Every));
    for channel in ["red", "green", "blue", "ha", "red@stars"] {
        assert!(listed(&document, channel).contains(&id), "{channel}");
    }

    // An input's own adjustment adds to the one for every input, rather
    // than taking its place as an own stretch does.
    let own = operation("Exposure", Accepts::Display).for_band("ha");
    let own_id = own.id;
    document
        .insert_step(StageKind::Stretch, usize::MAX, own)
        .unwrap();
    let ha = listed(&document, "ha");
    assert!(ha.contains(&id) && ha.contains(&own_id));

    // And back to red alone. The step keeps its id.
    document
        .set_input_step_scope(id, "ha", InputScope::Input("ha".to_string()))
        .unwrap();
    assert!(listed(&document, "ha").contains(&id));
    assert!(!listed(&document, "red").contains(&id));
}

#[test]
fn the_stars_adjustments_apply_as_any_inputs_do() {
    let mut document = document();
    let curves = operation("Curves", Accepts::Display).for_band("green@stars");
    let id = curves.id;
    document
        .insert_step(StageKind::Stretch, usize::MAX, curves)
        .unwrap();
    // The stars take the same three as any input.
    assert_eq!(
        document.input_scopes(id, "green@stars"),
        [
            InputScope::Input("green@stars".to_string()),
            InputScope::Group("rgb@stars".to_string()),
            InputScope::Every,
        ]
    );
    document
        .set_input_step_scope(
            id,
            "green@stars",
            InputScope::Group("rgb@stars".to_string()),
        )
        .unwrap();
    for channel in ["red@stars", "green@stars", "blue@stars"] {
        assert!(listed(&document, channel).contains(&id), "{channel}");
    }
    for channel in ["red", "green", "blue", "ha"] {
        assert!(!listed(&document, channel).contains(&id), "{channel}");
    }
    assert_eq!(
        Row::InputStep {
            channel: "blue@stars".to_string(),
            step: id
        }
        .words(&document),
        "R stars, G stars, B stars"
    );
}

#[test]
fn a_tool_or_a_deconvolution_applies_to_one_input_its_group_or_every_input() {
    let mut document = document();
    let tool = tool_step(json!({ "provider": "nxt" })).for_band("blue");
    let tool_id = tool.id;
    let deconvolution = operation(flow_operations::DECONVOLUTION, Accepts::Linear).for_band("blue");
    let deconvolution_id = deconvolution.id;
    document
        .insert_step(StageKind::Linear, usize::MAX, deconvolution)
        .unwrap();
    document
        .insert_step(StageKind::Linear, usize::MAX, tool)
        .unwrap();
    for id in [tool_id, deconvolution_id] {
        assert_eq!(
            document.input_scopes(id, "blue"),
            [
                InputScope::Input("blue".to_string()),
                InputScope::Group("rgb".to_string()),
                InputScope::Every,
            ]
        );
        document
            .set_input_step_scope(id, "blue", InputScope::Group("rgb".to_string()))
            .unwrap();
        for channel in ["red", "green", "blue"] {
            assert!(listed(&document, channel).contains(&id), "{channel}");
            assert!(changes_input(document.step(id).unwrap().1, channel));
        }
        assert!(!listed(&document, "ha").contains(&id));
        // Every input runs it on each, the stars taken out among them.
        document
            .set_input_step_scope(id, "blue", InputScope::Every)
            .unwrap();
        for channel in ["red", "ha", "blue@stars"] {
            assert!(listed(&document, channel).contains(&id), "{channel}");
            assert!(changes_input(document.step(id).unwrap().1, channel));
        }
        document
            .set_input_step_scope(id, "blue", InputScope::Group("rgb".to_string()))
            .unwrap();
    }
    // The two keep their order among the Linear steps.
    let linear: Vec<uuid::Uuid> = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .map(|step| step.id)
        .collect();
    assert_eq!(linear, [deconvolution_id, tool_id]);
    assert_eq!(
        group_applies_to(&document, document.step(tool_id).unwrap().1).as_deref(),
        Some("R, G, B together")
    );
}

#[test]
fn the_stars_take_tools_as_any_input_does_and_a_stretch_has_no_scope() {
    let mut document = document();
    let stretch = document.stage(StageKind::Stretch).steps[0].id;
    assert!(document.input_scopes(stretch, "red").is_empty());
    // A star removal of red, green and blue together, then a tool on the
    // stars of red: it goes after the removal, and takes the same choices
    // as a tool on a stack.
    let removal = tool_step(json!({ "provider": "sxt" })).for_band("rgb");
    document
        .insert_step(StageKind::Linear, usize::MAX, removal)
        .unwrap();
    let tool = tool_step(json!({ "provider": "nxt" })).for_band("red@stars");
    let at = new_tool_step_index(&document, "red@stars", tool.kind.name());
    assert_eq!(at, document.stage(StageKind::Linear).steps.len());
    let id = tool.id;
    document.insert_step(StageKind::Linear, at, tool).unwrap();
    assert_eq!(
        document.input_scopes(id, "red@stars"),
        [
            InputScope::Input("red@stars".to_string()),
            InputScope::Group("rgb@stars".to_string()),
            InputScope::Every,
        ]
    );
    assert!(changes_input(document.step(id).unwrap().1, "red@stars"));
    assert!(!changes_input(document.step(id).unwrap().1, "red"));
    document
        .set_input_step_scope(id, "red@stars", InputScope::Group("rgb@stars".to_string()))
        .unwrap();
    for channel in ["red@stars", "green@stars", "blue@stars"] {
        assert!(
            changes_input(document.step(id).unwrap().1, channel),
            "{channel}"
        );
    }
    // A line with its continuum subtracted is made after the tools run.
    let line_tool = tool_step(json!({ "provider": "nxt" })).for_band("ha@line");
    let line_id = line_tool.id;
    document
        .insert_step(StageKind::Linear, usize::MAX, line_tool)
        .unwrap();
    assert!(document.input_scopes(line_id, "ha@line").is_empty());
}

#[test]
fn the_tree_nests_a_groups_inputs_under_the_group_with_its_steps() {
    let mut document = document();
    let exposure = operation("Exposure", Accepts::Display).for_band("rgb@stars");
    let group_step = exposure.id;
    document
        .insert_step(StageKind::Stretch, usize::MAX, exposure)
        .unwrap();
    let own = operation("Curves", Accepts::Display).for_band("green@stars");
    let own_step = own.id;
    document
        .insert_step(StageKind::Stretch, usize::MAX, own)
        .unwrap();
    let folds = TreeFolds {
        open_inputs: ["green@stars".to_string()].into(),
        ..TreeFolds::default()
    };
    let rows: Vec<(Row, usize)> = tree_rows(&document, &Row::Final, &folds)
        .into_iter()
        .filter(|listed| listed.section == TreeSection::Stars)
        .map(|listed| {
            let depth = listed.row.depth(&document);
            (listed.row, depth)
        })
        .collect();
    let group = Row::InputGroup {
        band: "rgb@stars".to_string(),
        first: "red@stars".to_string(),
    };
    assert_eq!(
        rows,
        [
            (group.clone(), 0),
            (
                Row::InputStep {
                    channel: "red@stars".to_string(),
                    step: group_step
                },
                1
            ),
            (Row::Input("red@stars".to_string()), 1),
            (Row::Input("green@stars".to_string()), 1),
            (
                Row::InputStep {
                    channel: "green@stars".to_string(),
                    step: own_step
                },
                2
            ),
            (Row::InputStack("green@stars".to_string()), 2),
            (Row::Input("blue@stars".to_string()), 1),
        ]
    );
    assert_eq!(group.name(&document).unwrap(), "R stars, G stars, B stars");
    assert_eq!(group.words(&document), "group of 3 inputs · 1 step");
    assert_eq!(
        Row::Input("green@stars".to_string()).words(&document),
        "1 step"
    );
    // A group's step selected under another of its inputs is listed there.
    let selected = Row::InputStep {
        channel: "blue@stars".to_string(),
        step: group_step,
    };
    assert!(tree_rows(&document, &selected, &folds)
        .iter()
        .any(|listed| listed.row == selected));
    // Ha is in no group with another input of the picture: not nested.
    assert_eq!(Row::Input("ha".to_string()).depth(&document), 0);
}
