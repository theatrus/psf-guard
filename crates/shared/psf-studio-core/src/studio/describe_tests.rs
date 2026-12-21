use super::*;
use serde_json::Value;

fn document() -> Document {
    let settings: Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
    let mut document = document_from_color_setup("Test", &settings, &["red", "green"]).unwrap();
    // Only the input layers.
    let adjustments: Vec<uuid::Uuid> = document
        .layers()
        .iter()
        .filter(|layer| layer.source.is_adjustment())
        .map(|layer| layer.id)
        .collect();
    for id in adjustments {
        document.remove_layer(id);
    }
    document
}

#[test]
fn an_edit_is_named_by_what_it_changed() {
    let before = document();
    let ids: Vec<uuid::Uuid> = before.layers().iter().map(|layer| layer.id).collect();
    let name = |at: usize| before.layers()[at].name.clone();

    let mut after = before.clone();
    after.layer_mut(ids[0]).unwrap().opacity = 0.5;
    assert_eq!(
        describe_edit(&before, &after),
        format!("{}: opacity 100% → 50%", name(0))
    );

    // A Catalog color is kept with the document and left out at zero.
    let mut after = before.clone();
    after.layer_mut(ids[0]).unwrap().star_catalog_color = 1.25;
    assert_eq!(
        describe_edit(&before, &after),
        format!("{}: catalog color 0.00 → 1.25", name(0))
    );
    let kept = Document::from_json(&after.to_json()).unwrap();
    assert_eq!(kept.layers()[0].star_catalog_color, 1.25);
    assert!(!before.to_json().contains("star_catalog_color"));

    // What it changes is kept too, and left out while it is the hue alone.
    let mut darker = after.clone();
    darker.layer_mut(ids[0]).unwrap().star_catalog_change =
        crate::studio::StarCatalogChange::HueAndBrightness;
    assert_eq!(
        describe_edit(&after, &darker),
        format!(
            "{}: catalog color changes hue → hue and brightness",
            name(0)
        )
    );
    let json = darker.to_json();
    assert!(json.contains("\"star_catalog_change\": \"hue_and_brightness\""));
    assert_eq!(
        Document::from_json(&json).unwrap().layers()[0].star_catalog_change,
        crate::studio::StarCatalogChange::HueAndBrightness
    );
    assert!(!after.to_json().contains("star_catalog_change"));

    let mut after = before.clone();
    after.layer_mut(ids[1]).unwrap().visible = false;
    assert_eq!(describe_edit(&before, &after), format!("Hid {}", name(1)));

    let mut after = before.clone();
    after.step_layer(ids[1], false);
    let moved = describe_edit(&before, &after);
    assert!(moved.starts_with("Moved "), "{moved}");

    let mut after = before.clone();
    let step = StepRecord::new(StepKind::Operation {
        operation: "Curves".to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({ "amount": 0.25 }),
    });
    let step_id = step.id;
    after.insert_layer_step(ids[0], step).unwrap();
    assert_eq!(
        describe_edit(&before, &after),
        format!("Added Curves to {}", name(0))
    );
    let mut changed = after.clone();
    changed.set_step_settings(step_id, serde_json::json!({ "amount": 0.5 }));
    assert_eq!(
        describe_edit(&after, &changed),
        format!("Curves of {}: amount 0.25 → 0.50", name(0))
    );

    let mut after = before.clone();
    after.headroom = Some(2.0);
    after.layer_mut(ids[0]).unwrap().opacity = 0.4;
    after.layer_mut(ids[1]).unwrap().opacity = 0.3;
    assert_eq!(
        describe_edit(&before, &after),
        format!(
            "Made the picture HDR, 2 stops; {}: opacity 100% → 40% and 1 more",
            name(0)
        )
    );
    assert_eq!(describe_edit(&before, &before), "Changed the document");
}

/// A crop changed by quarter turns is a turn of the picture; any other
/// change of the crop is a crop.
#[test]
fn a_quarter_turn_is_named_as_a_turn() {
    let region = |angle: f32| CropRecord::Region {
        x: 100,
        y: -100,
        width: 400,
        height: 600,
        angle,
    };
    let base = document();
    let with = |crop: CropRecord| {
        let mut document = base.clone();
        document.crop = crop;
        document
    };
    let upright = with(CropRecord::Automatic);
    assert_eq!(
        describe_edit(&upright, &with(region(90.0))),
        "Turned the picture 90° right"
    );
    assert_eq!(
        describe_edit(&upright, &with(region(-90.0))),
        "Turned the picture 90° left"
    );
    assert_eq!(
        describe_edit(&with(region(90.0)), &with(region(-90.0))),
        "Turned the picture 180°"
    );
    assert_eq!(
        describe_edit(&with(region(180.0)), &upright),
        "Turned the picture 180°"
    );
    // The same turn with another rectangle, and a turn by another angle.
    assert_eq!(
        describe_edit(
            &with(region(90.0)),
            &with(CropRecord::Region {
                x: 0,
                y: 0,
                width: 300,
                height: 500,
                angle: 90.0
            })
        ),
        "Changed the crop"
    );
    assert_eq!(
        describe_edit(&upright, &with(region(12.5))),
        "Changed the crop"
    );
    assert_eq!(
        describe_edit(&upright, &with(CropRecord::Whole)),
        "Changed the crop"
    );
}

/// The intent an export reaches its color space with is the document's:
/// the default is left out of the file, so a document that never chose is
/// saved as before, and a change is one edit with its own name.
#[test]
fn an_exports_intent_is_kept_and_named() {
    use seiza_compose::space::{Intent, OutputSpace, Proof};
    let before = document();
    assert_eq!(before.output_intent(), Intent::Relative);
    assert!(!before.to_json().contains("output_intent"));

    let mut after = before.clone();
    after.set_output_intent(Intent::Perceptual);
    assert_eq!(describe_edit(&before, &after), "Perceptual export intent");
    let read: Document = serde_json::from_str(&after.to_json()).unwrap();
    assert_eq!(
        read.proof(),
        Proof {
            space: OutputSpace::DisplayP3,
            intent: Intent::Perceptual,
        }
    );
    after.set_output_intent(Intent::Relative);
    assert!(!after.to_json().contains("output_intent"));
}
