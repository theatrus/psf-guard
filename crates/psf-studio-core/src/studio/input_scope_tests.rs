//! What a step of the inputs applies to, and moving it among one input,
//! its group and every input.

use super::InputName;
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
        if band.is_stack() {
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
    // So are the lines continuum subtraction made from a group's inputs.
    assert_eq!(input_group_of("ha@line").unwrap().0, "lines@line");
    assert_eq!(input_group_of("luminance"), None);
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
fn the_tree_nests_a_groups_inputs_and_lists_its_steps_in_each_in_run_order() {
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
    // The group's step is in each member's list, at its place in the order
    // that input's steps run: here before green's own Curves.
    let step = |channel: &str, step| Row::InputStep {
        channel: channel.to_string(),
        step,
    };
    assert_eq!(
        rows,
        [
            (group.clone(), 0),
            (Row::Input("red@stars".to_string()), 1),
            (Row::Input("green@stars".to_string()), 1),
            (step("green@stars", own_step), 2),
            (step("green@stars", group_step), 2),
            (Row::InputStack("green@stars".to_string()), 2),
            (Row::Input("blue@stars".to_string()), 1),
        ]
    );
    assert_eq!(group.name(&document).unwrap(), "R stars, G stars, B stars");
    assert_eq!(group.words(&document), "group of 3 inputs · 1 shared step");
    assert_eq!(
        Row::Input("green@stars".to_string()).words(&document),
        "2 steps"
    );
    // An input lists it once it is open, as blue's stars are when the step
    // is selected under them.
    let selected = step("blue@stars", group_step);
    assert!(tree_rows(&document, &selected, &folds)
        .iter()
        .any(|listed| listed.row == selected));
    // Ha is in no group with another input of the picture: not nested.
    assert_eq!(Row::Input("ha".to_string()).depth(&document), 0);
}

/// A Star stretch is a step of the stars it stretches: one input's, or a
/// group's together. Any stars take one, and a document from before the
/// step said whose stars it stretches keeps the stars of red, green and
/// blue.
#[test]
fn a_star_stretch_is_a_step_of_the_stars_it_stretches() {
    use crate::studio::{
        flow_operations as op, input_steps, star_stretch_members, star_stretch_step,
        stars_follow_star_stretch, tool_step,
    };
    let names = ["ha", "oiii", "ha@stars", "oiii@stars", "red", "red@stars"].map(String::from);
    let mut document = crate::studio::document_from_color_setup(
        "Stars",
        &serde_json::json!({}),
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
    )
    .unwrap();
    assert!(star_stretch_step(&document, "ha@stars").is_none());
    document.add_star_stretch("lines@stars");
    let id = star_stretch_step(&document, "ha@stars").unwrap().id;
    let listed = |document: &Document, channel: &str| {
        input_steps(document, channel)
            .iter()
            .any(|step| step.id == id)
    };
    assert!(listed(&document, "ha@stars") && listed(&document, "oiii@stars"));
    assert!(!listed(&document, "red@stars") && !listed(&document, "ha"));
    assert_eq!(
        star_stretch_members(star_stretch_step(&document, "oiii@stars").unwrap()),
        ["sii@stars", "ha@stars", "oiii@stars"]
    );
    // The stars stay linear for it once a star removal takes them out.
    assert!(!stars_follow_star_stretch(&document, "ha"));
    let mut removal = tool_step(serde_json::json!({ "provider": "sxt" }));
    assert_eq!(removal.kind.name(), op::STAR_REMOVAL);
    removal.band = Some("ha".to_string());
    document
        .insert_step(StageKind::Linear, usize::MAX, removal)
        .unwrap();
    assert!(stars_follow_star_stretch(&document, "ha"));
    assert!(!stars_follow_star_stretch(&document, "oiii"));

    // Its scope is one input's stars or the group's, never every input.
    assert_eq!(
        document.input_scopes(id, "ha@stars"),
        [
            InputScope::Input("ha@stars".to_string()),
            InputScope::Group("lines@stars".to_string())
        ]
    );
    document
        .set_input_step_scope(id, "ha@stars", InputScope::Input("ha@stars".to_string()))
        .unwrap();
    assert!(listed(&document, "ha@stars") && !listed(&document, "oiii@stars"));

    // An older document's Star stretch had no band.
    let mut older: serde_json::Value = serde_json::from_str(&document.to_json()).unwrap();
    let stretch = StageKind::Stretch as usize;
    for step in older["stages"][stretch]["steps"].as_array_mut().unwrap() {
        if step["id"] == id.to_string() {
            step["band"] = serde_json::Value::Null;
        }
    }
    let read = Document::from_json(&older.to_string()).unwrap();
    // Reading upgraded it, so PSF Studio saves it in the new form; a
    // document already in that form is left as its file has it.
    assert!(read.upgraded.0);
    assert!(!Document::from_json(&read.to_json()).unwrap().upgraded.0);
    assert_eq!(read.step(id).unwrap().1.band.as_deref(), Some("rgb@stars"));
    assert!(listed(&read, "red@stars") && !listed(&read, "ha@stars"));
}

/// The tree's row for an adjustment of a group of inputs says when it
/// works on them combined.
#[test]
fn a_combined_adjustment_says_so_in_its_row() {
    let mut document = document();
    let mut curves = operation("Curves", Accepts::Display);
    curves.band = Some("rgb".to_string());
    let id = curves.id;
    document
        .insert_step(StageKind::Stretch, usize::MAX, curves)
        .unwrap();
    let words = |document: &Document| {
        crate::studio::group_applies_to(document, document.step(id).unwrap().1).unwrap()
    };
    assert_eq!(words(&document), "R, G, B");
    assert!(document.set_step_combined(id, true));
    assert_eq!(words(&document), "R, G, B combined");
}
