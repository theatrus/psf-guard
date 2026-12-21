//! Moving a Star removal step before or after the stretch.

use serde_json::{json, Value};
use uuid::Uuid;

use super::*;

const SIX: [&str; 6] = ["red", "green", "blue", "ha", "oiii", "sii"];

fn document(channels: &[&str], recipe: &str) -> Document {
    let settings: Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
    let mut document = document_from_color_setup("Default", &settings, channels).unwrap();
    let names: Vec<String> = channels.iter().map(|name| name.to_string()).collect();
    let recipe = RECIPES.iter().find(|known| known.name == recipe).unwrap();
    assert!(document.use_recipe(recipe, &names));
    document
}

/// Adds a Star removal step for `target` among the inputs.
fn remove_stars(document: &mut Document, target: StepTarget) -> Uuid {
    let step = tool_step(json!({ "provider": "sxt" }));
    let id = step.id;
    document
        .add_step(&target, step, &Default::default())
        .unwrap();
    id
}

/// The layers, bottom first: each one's name, with what it is in brackets
/// for a layer that shows no input, and whether it is shown.
fn stack(document: &Document) -> Vec<(String, bool)> {
    document
        .layers()
        .iter()
        .map(|layer| {
            let name = match &layer.source {
                LayerSource::Band { band } => band.clone(),
                LayerSource::Group => format!("[{}]", layer.name),
                LayerSource::Adjust { step } => format!("[{}]", step.kind.name()),
                LayerSource::Step { .. } => "[stars]".to_string(),
                _ => "[other]".to_string(),
            };
            (name, layer.visible)
        })
        .collect()
}

fn shown(names: &[&str]) -> Vec<(String, bool)> {
    names
        .iter()
        .map(|name| match name.strip_suffix(" (hidden)") {
            Some(name) => (name.to_string(), false),
            None => (name.to_string(), true),
        })
        .collect()
}

fn linear_star_removals(document: &Document) -> Vec<Option<String>> {
    document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .filter(|step| step.kind.name() == flow_operations::STAR_REMOVAL)
        .map(|step| step.band.clone())
        .collect()
}

/// A removal for the narrowband lines goes into their part as a tool
/// layer, with a layer of its stars above it. A picture that showed none
/// of those stars, because it takes its stars from red, green and blue,
/// starts with that layer hidden. Moving the step back makes the document
/// what it was.
#[test]
fn a_removal_for_a_group_of_stacks_moves_into_their_part_and_back() {
    let mut document = document(&SIX, "Narrowband with RGB stars");
    let lines = remove_stars(&mut document, StepTarget::InputGroup("lines".to_string()));
    let color = remove_stars(&mut document, StepTarget::InputGroup("rgb".to_string()));
    let before = document.clone();
    assert_eq!(
        document.star_removal_runs(lines),
        Some(StarRemovalRuns::BeforeStretch)
    );

    let row = document
        .set_star_removal_runs(lines, StarRemovalRuns::AfterStretch)
        .unwrap();
    assert_eq!(
        document.star_removal_runs(lines),
        Some(StarRemovalRuns::AfterStretch)
    );
    assert_eq!(linear_star_removals(&document), [Some("rgb".to_string())]);
    assert_eq!(
        stack(&document),
        shown(&[
            "oiii",
            "ha",
            "sii",
            "[Star removal]",
            "[stars] (hidden)",
            "[Nebula]",
            "blue@stars",
            "green@stars",
            "red@stars",
            "[RGB stars]",
        ])
    );
    let holder = document.layer_of_adjustment(lines).unwrap();
    assert_eq!(row, Row::Layer(holder));
    // Both new layers are in the Nebula part, and the stars are screened.
    let nebula = document.parts()[0].id;
    let stars = document
        .layers()
        .iter()
        .find(|layer| matches!(layer.source, LayerSource::Step { step, .. } if step == lines))
        .unwrap();
    assert_eq!(stars.group, Some(nebula));
    assert_eq!(stars.blend, BlendMode::Screen);
    assert_eq!(
        document
            .layers()
            .iter()
            .find(|layer| layer.id == holder)
            .unwrap()
            .group,
        Some(nebula)
    );
    // The Star stretch of the color stars stays, as does their removal.
    assert!(star_stretch_step(&document, "red@stars").is_some());
    assert_eq!(
        document.star_removal_runs(color),
        Some(StarRemovalRuns::BeforeStretch)
    );

    let row = document
        .set_star_removal_runs(lines, StarRemovalRuns::BeforeStretch)
        .unwrap();
    assert_eq!(
        row,
        Row::InputStep {
            channel: "sii".to_string(),
            step: lines
        }
    );
    assert_eq!(stack(&document), stack(&before));
    assert_eq!(
        document.step(lines).unwrap().1.band.as_deref(),
        Some("lines")
    );
    // The same Linear steps; a tool that comes back goes after the tools
    // already there.
    let mut steps = document.stage(StageKind::Linear).steps.clone();
    let mut steps_before = before.stage(StageKind::Linear).steps.clone();
    steps.sort_by_key(|step| step.id);
    steps_before.sort_by_key(|step| step.id);
    assert_eq!(steps, steps_before);
}

/// The stars the step made as inputs go when it moves: the part that
/// showed them, and the Star stretch that applied to them alone. The layer
/// of the step's stars is shown in their place.
#[test]
fn the_stars_inputs_of_a_removal_go_when_it_runs_after_the_stretch() {
    let mut document = document(&SIX, "Narrowband with stars colored from Ha and OIII");
    let lines = remove_stars(&mut document, StepTarget::InputGroup("lines".to_string()));
    assert!(star_stretch_step(&document, "ha@stars").is_some());
    document
        .set_star_removal_runs(lines, StarRemovalRuns::AfterStretch)
        .unwrap();
    assert_eq!(
        stack(&document),
        shown(&["oiii", "ha", "sii", "[Star removal]", "[stars]", "[Nebula]"])
    );
    assert!(star_stretch_step(&document, "ha@stars").is_none());
    assert!(linear_star_removals(&document).is_empty());
}

/// The Seiza star removal model reads linear images, so its step stays
/// before the stretch; with another tool the same step moves.
#[test]
fn a_removal_with_the_seiza_model_stays_before_the_stretch() {
    let mut document = document(&["luminance", "red", "green", "blue"], "LRGB");
    let step = remove_stars(&mut document, StepTarget::Input("luminance".to_string()));
    document.set_step_settings(step, json!({ "provider": "starless-model" }));
    let before = document.clone();
    let refused = document
        .set_star_removal_runs(step, StarRemovalRuns::AfterStretch)
        .unwrap_err();
    assert!(
        refused.to_string().contains(MODEL_RUNS_BEFORE_STRETCH),
        "{refused}"
    );
    assert_eq!(document, before);
    assert_eq!(
        document.star_removal_runs(step),
        Some(StarRemovalRuns::BeforeStretch)
    );

    document.set_step_settings(step, json!({ "provider": "sxt" }));
    document
        .set_star_removal_runs(step, StarRemovalRuns::AfterStretch)
        .unwrap();
    assert_eq!(
        document.star_removal_runs(step),
        Some(StarRemovalRuns::AfterStretch)
    );
}

/// A removal for one input that one layer shows becomes that layer's own
/// step, and adds its stars back over the layer when a layer showed them.
/// A second removal that still takes those stars out keeps their layer.
#[test]
fn a_removal_for_one_input_becomes_its_layer_s_own_step() {
    let mut document = document(&["luminance", "red", "green", "blue"], "LRGB");
    let step = remove_stars(&mut document, StepTarget::Input("luminance".to_string()));
    let luminance = document
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, LayerSource::Band { band } if band == "luminance"))
        .unwrap()
        .id;
    let before = stack(&document);
    let row = document
        .set_star_removal_runs(step, StarRemovalRuns::AfterStretch)
        .unwrap();
    assert_eq!(
        row,
        Row::LayerStep {
            layer: luminance,
            step
        }
    );
    assert_eq!(stack(&document), before);
    assert_eq!(document.step_target(step), Some(StepTarget::Own(luminance)));
    // No layer showed the stars of luminance, so the step does not add
    // them back.
    let tool = tool_of(document.step(step).unwrap().1).unwrap();
    assert!(!stars_shown(tool));

    let row = document
        .set_star_removal_runs(step, StarRemovalRuns::BeforeStretch)
        .unwrap();
    assert_eq!(
        row,
        Row::InputStep {
            channel: "luminance".to_string(),
            step
        }
    );
    let record = document.step(step).unwrap().1;
    assert_eq!(record.band.as_deref(), Some("luminance"));
    assert!(tool_of(record).unwrap().get(STARS_SHOWN_KEY).is_none());

    // With a layer that shows the stars, the step adds them back, and the
    // layer goes; unless another removal still takes those stars out.
    let mut shows = document.clone();
    let mut layer = LayerRecord::new(
        "L stars",
        LayerSource::Band {
            band: "luminance@stars".to_string(),
        },
    );
    layer.blend = BlendMode::Screen;
    shows.insert_layer_above(None, layer).unwrap();
    let mut both = shows.clone();
    shows
        .set_star_removal_runs(step, StarRemovalRuns::AfterStretch)
        .unwrap();
    assert!(stars_shown(tool_of(shows.step(step).unwrap().1).unwrap()));
    assert!(!stack(&shows)
        .iter()
        .any(|(name, _)| name == "luminance@stars"));

    remove_stars(&mut both, StepTarget::EveryInput);
    both.set_star_removal_runs(step, StarRemovalRuns::AfterStretch)
        .unwrap();
    assert!(stack(&both)
        .iter()
        .any(|(name, _)| name == "luminance@stars"));
}

/// A tool layer above layers of several groups of stacks goes back as a
/// removal for every input, and one in a part as a removal for the part's
/// stacks. A step that is no star removal, or whose inputs no layer shows,
/// is refused and the document stays as it was.
#[test]
fn a_tool_layer_goes_back_to_the_inputs_its_layers_show() {
    let mut document = document(&["luminance", "red", "green", "blue"], "LRGB");
    let step = tool_step(json!({ "provider": "sxt" }));
    let id = step.id;
    document.add_picture_step(step);
    assert_eq!(
        document.star_removal_runs(id),
        Some(StarRemovalRuns::AfterStretch)
    );
    document
        .set_star_removal_runs(id, StarRemovalRuns::BeforeStretch)
        .unwrap();
    assert_eq!(linear_star_removals(&document), [None]);
    assert!(!stack(&document)
        .iter()
        .any(|(name, _)| name == "[stars]" || name == "[Star removal]"));

    // A stretch is not a star removal.
    let stretch = document.stage(StageKind::Stretch).steps[0].id;
    assert_eq!(document.star_removal_runs(stretch), None);
    assert!(document
        .set_star_removal_runs(stretch, StarRemovalRuns::AfterStretch)
        .is_err());

    // No layer shows hydrogen in an LRGB picture.
    let mut narrow = document_from_color_setup(
        "Default",
        &serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap(),
        &["luminance", "red", "green", "blue", "ha"],
    )
    .unwrap();
    let names: Vec<String> = narrow.channels();
    let recipe = RECIPES.iter().find(|known| known.name == "LRGB").unwrap();
    assert!(narrow.use_recipe(recipe, &names));
    let hydrogen = remove_stars(&mut narrow, StepTarget::Input("ha".to_string()));
    let before = narrow.clone();
    assert!(narrow
        .set_star_removal_runs(hydrogen, StarRemovalRuns::AfterStretch)
        .is_err());
    assert_eq!(narrow, before);
}
