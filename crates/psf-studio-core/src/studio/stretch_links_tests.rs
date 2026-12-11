use super::flow_operations as op;
use super::*;
use serde_json::{json, Value};
use uuid::Uuid;

const LINES: [&str; 3] = ["ha", "oiii", "sii"];

fn document() -> Document {
    let settings: Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
    let mut document = document_from_color_setup("Default", &settings, &LINES).unwrap();
    document.use_starting_stretch();
    document
}

fn names(inputs: &[&str]) -> Vec<String> {
    inputs.iter().map(|input| input.to_string()).collect()
}

fn first_stretch(document: &Document, input: &str) -> Uuid {
    document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.kind.name() == op::STRETCH && step.band.as_deref() == Some(input))
        .unwrap()
        .id
}

fn model(document: &Document, input: &str) -> Value {
    let (_, step) = document.step(first_stretch(document, input)).unwrap();
    match &step.kind {
        StepKind::Operation { settings, .. } => settings["model"].clone(),
        _ => unreachable!(),
    }
}

#[test]
fn linked_inputs_form_a_group_and_take_the_first_one_s_stretch() {
    let mut document = document();
    assert!(document.stretch_links().is_empty());
    let mut settings = json!({ "model": starting_stretch("masked") });
    settings["model"]["target_background"] = json!(0.1);
    assert!(document.set_step_settings(first_stretch(&document, "ha"), settings));

    assert!(document.link_stretches(&names(&["ha", "oiii"])));
    assert_eq!(document.stretch_links(), [names(&["ha", "oiii"])]);
    assert_eq!(document.stretch_linked_with("oiii"), names(&["ha"]));
    assert!(document.stretch_linked_with("sii").is_empty());
    // Oxygen took hydrogen's stretch, and sulfur kept its own.
    assert_eq!(model(&document, "oiii"), model(&document, "ha"));
    assert_ne!(model(&document, "sii"), model(&document, "ha"));
}

#[test]
fn a_change_to_one_linked_stretch_reaches_its_partners() {
    let mut document = document();
    assert!(document.link_stretches(&names(&["ha", "oiii"])));
    let step = first_stretch(&document, "oiii");
    let mut settings = match &document.step(step).unwrap().1.kind {
        StepKind::Operation { settings, .. } => settings.clone(),
        _ => unreachable!(),
    };
    settings["model"]["target_background"] = json!(0.07);
    assert!(document.set_step_settings(step, settings));
    assert_eq!(model(&document, "ha")["target_background"], json!(0.07));
    // The link is no setting, so writing the settings leaves it.
    assert_eq!(document.stretch_links(), [names(&["ha", "oiii"])]);
    // Sulfur is not linked and does not follow.
    assert_ne!(model(&document, "sii")["target_background"], json!(0.07));
}

#[test]
fn a_link_needs_two_inputs_with_a_stretch_step() {
    let mut document = document();
    assert!(!document.link_stretches(&names(&["ha"])));
    assert!(!document.link_stretches(&names(&["ha", "ha"])));
    assert!(!document.link_stretches(&names(&["ha", "luminance"])));
    assert!(document.stretch_links().is_empty());
}

#[test]
fn unlinking_one_of_two_ends_the_group_and_one_of_three_leaves_two() {
    let mut document = document();
    assert!(document.link_stretches(&names(&LINES)));
    assert_eq!(document.stretch_links(), [names(&LINES)]);
    assert!(document.unlink_stretch("sii"));
    assert_eq!(document.stretch_links(), [names(&["ha", "oiii"])]);
    assert!(document.unlink_stretch("ha"));
    assert!(document.stretch_links().is_empty());
    assert!(!document.unlink_stretch("oiii"));
}

#[test]
fn linking_an_input_again_takes_it_out_of_its_old_group() {
    let mut document = document();
    assert!(document.link_stretches(&names(&LINES)));
    assert!(document.link_stretches(&names(&["oiii", "sii"])));
    assert_eq!(document.stretch_links(), [names(&["oiii", "sii"])]);
    assert!(document.stretch_linked_with("ha").is_empty());
}

#[test]
fn an_input_whose_first_stretch_is_off_is_stretched_on_its_own() {
    let mut document = document();
    assert!(document.link_stretches(&names(&LINES)));
    document.set_step_enabled(first_stretch(&document, "sii"), false);
    assert_eq!(document.stretch_links(), [names(&["ha", "oiii"])]);
    document.set_step_enabled(first_stretch(&document, "oiii"), false);
    assert!(document.stretch_links().is_empty());
}

#[test]
fn a_link_is_saved_with_the_document_and_a_plain_step_saves_none() {
    let mut document = document();
    let plain = serde_json::to_string(&document).unwrap();
    assert!(!plain.contains("linked_inputs"));
    assert!(document.link_stretches(&names(&["ha", "oiii"])));
    let saved = serde_json::to_string(&document).unwrap();
    let opened: Document = serde_json::from_str(&saved).unwrap();
    assert_eq!(opened.stretch_links(), [names(&["ha", "oiii"])]);
}

#[test]
fn history_says_which_stretches_were_linked_and_unlinked() {
    let before = document();
    let mut linked = before.clone();
    assert!(linked.link_stretches(&names(&LINES)));
    assert_eq!(
        describe_edit(&before, &linked),
        "Linked the stretches of Ha, OIII and SII"
    );
    // One input out of three leaves a group of two, which is no new link.
    let mut two = linked.clone();
    assert!(two.unlink_stretch("sii"));
    assert_eq!(describe_edit(&linked, &two), "Unlinked the stretch of SII");
    let mut apart = two.clone();
    assert!(apart.unlink_stretch("oiii"));
    assert_eq!(
        describe_edit(&two, &apart),
        "Unlinked the stretches of Ha and OIII"
    );
}
