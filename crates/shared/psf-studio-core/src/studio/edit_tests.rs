//! Every edit command: what it changes, what it holds to a range, and what
//! it refuses.

use super::*;
use serde_json::{json, Value};
use uuid::Uuid;

fn document(channels: &[&str]) -> Document {
    let settings: Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
    document_from_color_setup("Default", &settings, channels).unwrap()
}

fn edited(document: &Document, command: EditCommand) -> Result<Document, StudioError> {
    apply_edits(document, vec![command]).map(|(document, _)| document)
}

fn refusal(document: &Document, command: EditCommand) -> String {
    edited(document, command).unwrap_err().to_string()
}

fn settings_of(document: &Document, step: Uuid) -> Value {
    match &document.step(step).unwrap().1.kind {
        StepKind::Operation { settings, .. } => settings.clone(),
        StepKind::Heal { .. } => Value::Null,
    }
}

/// The first Stretch step of `channel`.
fn stretch_of(document: &Document, channel: &str) -> Uuid {
    input_steps(document, channel)
        .into_iter()
        .map(|step| step.id)
        .find(|id| document.step(*id).unwrap().1.kind.name() == flow_operations::STRETCH)
        .unwrap()
}

/// A document with a Tone and color step on the picture, and the step.
fn with_tone(document: &Document) -> (Document, Uuid, Uuid) {
    let (document, applied) = apply_edits(
        document,
        vec![EditCommand::AddPictureStep {
            operation: step_operations::TONE.to_string(),
            step: None,
            layer: None,
        }],
    )
    .unwrap();
    let EditCommand::AddPictureStep {
        step: Some(step),
        layer: Some(layer),
        ..
    } = applied[0]
    else {
        panic!("the applied command has the ids it made");
    };
    (document, step, layer)
}

#[test]
fn a_step_s_setting_is_set_and_held_to_its_range() {
    let document = document(&["ha", "oiii", "sii"]);
    let stretch = stretch_of(&document, "ha");
    let kind = settings_of(&document, stretch)["model"]["type"]
        .as_str()
        .unwrap()
        .to_string();
    let (key, _, low, high) = stretch_settings(&kind)[0];
    let before = document.to_json();
    let set = |value: f64| {
        edited(
            &document,
            EditCommand::SetStepSetting {
                step: stretch,
                path: format!("model/{key}"),
                value: json!(value),
            },
        )
        .unwrap()
    };
    let middle = ((low + high) / 2.0 * 100.0).round() / 100.0;
    assert_eq!(settings_of(&set(middle), stretch)["model"][key], middle);
    assert_eq!(settings_of(&set(1.0e9), stretch)["model"][key], high);
    assert_eq!(settings_of(&set(-1.0e9), stretch)["model"][key], low);
    // The document given is not changed.
    assert_eq!(document.to_json(), before);

    let unknown = refusal(
        &document,
        EditCommand::SetStepSetting {
            step: stretch,
            path: "model/no_such".to_string(),
            value: json!(1),
        },
    );
    assert!(unknown.contains("no_such"), "{unknown}");
    let not_a_number = refusal(
        &document,
        EditCommand::SetStepSetting {
            step: stretch,
            path: format!("model/{key}"),
            value: json!("high"),
        },
    );
    assert!(not_a_number.contains("number"), "{not_a_number}");
    let gone = refusal(
        &document,
        EditCommand::SetStepSetting {
            step: Uuid::nil(),
            path: "amount".to_string(),
            value: json!(1),
        },
    );
    assert!(gone.contains("no step"), "{gone}");
}

#[test]
fn a_step_and_a_layer_are_turned_on_and_off() {
    let document = document(&["ha", "oiii", "sii"]);
    let stretch = stretch_of(&document, "ha");
    let off = edited(
        &document,
        EditCommand::SetStepEnabled {
            step: stretch,
            enabled: false,
        },
    )
    .unwrap();
    assert!(!off.step(stretch).unwrap().1.enabled);
    assert!(refusal(
        &document,
        EditCommand::SetStepEnabled {
            step: Uuid::nil(),
            enabled: false
        }
    )
    .contains("no step"));

    let layer = document.layers()[0].id;
    let hidden = edited(
        &document,
        EditCommand::SetLayerEnabled {
            layer,
            enabled: false,
        },
    )
    .unwrap();
    assert!(!hidden.layers()[0].visible);
    assert!(refusal(
        &document,
        EditCommand::SetLayerEnabled {
            layer: Uuid::nil(),
            enabled: true
        }
    )
    .contains("no layer"));

    // An adjustment layer's step is on while its layer is shown.
    let (document, step, layer) = with_tone(&document);
    let off = edited(
        &document,
        EditCommand::SetStepEnabled {
            step,
            enabled: false,
        },
    )
    .unwrap();
    assert!(!off.layers().iter().find(|l| l.id == layer).unwrap().visible);
}

#[test]
fn a_layer_s_opacity_and_blend_are_set() {
    let document = document(&["ha", "oiii", "sii"]);
    let layer = document.layers()[0].id;
    let half = edited(
        &document,
        EditCommand::SetLayerOpacity {
            layer,
            opacity: 0.5,
        },
    )
    .unwrap();
    assert_eq!(half.layers()[0].opacity, 0.5);
    let over = edited(
        &document,
        EditCommand::SetLayerOpacity {
            layer,
            opacity: 7.0,
        },
    )
    .unwrap();
    assert_eq!(over.layers()[0].opacity, 1.0);
    assert!(refusal(
        &document,
        EditCommand::SetLayerOpacity {
            layer,
            opacity: f64::NAN
        }
    )
    .contains("number"));

    let screened = edited(
        &document,
        EditCommand::SetLayerBlend {
            layer,
            blend: "screen".to_string(),
        },
    )
    .unwrap();
    assert_eq!(screened.layers()[0].blend, BlendMode::Screen);
    // A layer that shows an input is named after its blend.
    if let LayerSource::Band { band } = &screened.layers()[0].source {
        assert_eq!(
            screened.layers()[0].name,
            layer_name(
                band,
                screened.layers()[0].color.unwrap_or([1.0; 3]),
                BlendMode::Screen
            )
        );
    }
    let unknown = refusal(
        &document,
        EditCommand::SetLayerBlend {
            layer,
            blend: "dissolve".to_string(),
        },
    );
    assert!(
        unknown.contains("dissolve") && unknown.contains("screen"),
        "{unknown}"
    );
}

#[test]
fn a_picture_step_is_added_with_its_starting_settings_and_removed() {
    let document = document(&["ha", "oiii", "sii"]);
    let layers = document.layers().len();
    let (added, step, layer) = with_tone(&document);
    assert_eq!(added.layers().len(), layers + 1);
    assert_eq!(added.layers().last().unwrap().id, layer);
    assert_eq!(added.layer_of_adjustment(step), Some(layer));
    assert_eq!(
        settings_of(&added, step),
        starting_settings(step_operations::TONE)
    );

    // The same commands applied again make the same document.
    let again = edited(
        &document,
        EditCommand::AddPictureStep {
            operation: step_operations::TONE.to_string(),
            step: Some(step),
            layer: Some(layer),
        },
    )
    .unwrap();
    assert_eq!(again.to_json(), added.to_json());
    let twice = refusal(
        &added,
        EditCommand::AddPictureStep {
            operation: step_operations::TONE.to_string(),
            step: Some(step),
            layer: Some(Uuid::new_v4()),
        },
    );
    assert!(twice.contains("already"), "{twice}");

    // A step's opacity is its adjustment layer's.
    let faded = edited(
        &added,
        EditCommand::SetStepOpacity {
            step,
            opacity: 0.25,
        },
    )
    .unwrap();
    assert_eq!(faded.layers().last().unwrap().opacity, 0.25);
    let input_step = stretch_of(&added, "ha");
    assert!(refusal(
        &added,
        EditCommand::SetStepOpacity {
            step: input_step,
            opacity: 0.5
        }
    )
    .contains("applied in full"));

    let removed = edited(&added, EditCommand::RemovePictureStep { step }).unwrap();
    assert_eq!(removed.to_json(), document.to_json());

    // A step that needs a tool or the canvas is not added here, and a
    // step of an input is not removed here.
    let tool = refusal(
        &document,
        EditCommand::AddPictureStep {
            operation: flow_operations::NOISE_REDUCTION.to_string(),
            step: None,
            layer: None,
        },
    );
    assert!(
        tool.contains("PSF Studio") && tool.contains("Tone and color"),
        "{tool}"
    );
    let of_input = refusal(&added, EditCommand::RemovePictureStep { step: input_step });
    assert!(of_input.contains("PSF Studio"), "{of_input}");
}

/// A mask is written as pixel math: the expression of the mask as it was
/// reads the same inputs, and another expression changes what it reads. An
/// expression that does not read, or names no input of the picture, is
/// refused with the reason.
#[test]
fn a_mask_is_written_as_pixel_math() {
    let mut document = document(&["ha", "oiii", "sii", "red"]);
    let names =
        |names: &[&str]| -> Vec<String> { names.iter().map(|name| name.to_string()).collect() };
    let id = document.add_mask(SharedMask::new(names(&["ha", "oiii"])));
    let as_it_was = document.mask(id).unwrap().pixel_math();
    assert_eq!(as_it_was, "p = Ha * OIII;\np ^ ~p");
    document.set_mask_expression(id, &as_it_was).unwrap();
    let mask = document.mask(id).unwrap();
    assert_eq!(mask.inputs, names(&["ha", "oiii"]));
    assert_eq!(mask.pixel_math(), as_it_was);
    assert_eq!(mask.name, "Ha × OIII signal");

    document
        .set_mask_expression(id, " max(SII, OIII) * ~red ")
        .unwrap();
    let mask = document.mask(id).unwrap();
    assert_eq!(mask.inputs, names(&["sii", "oiii", "red"]));
    assert_eq!(mask.expression.as_deref(), Some("max(SII, OIII) * ~red"));
    let read = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(read.mask(id), document.mask(id));
    // Red is written by its role name, since its label is R.
    let red = document.add_mask(SharedMask::new(names(&["red"])));
    assert_eq!(document.mask(red).unwrap().pixel_math(), "red ^ ~red");

    let unread = document.set_mask_expression(id, "ha +").unwrap_err();
    assert_eq!(unread, "At character 5: A value is expected at the end.");
    let unknown = document.set_mask_expression(id, "ha * nii").unwrap_err();
    assert!(
        unknown.starts_with("There is no input `nii`. The inputs are ha, oiii"),
        "{unknown}"
    );
    // A refused expression leaves the mask as it was.
    assert_eq!(
        document.mask(id).unwrap().inputs,
        names(&["sii", "oiii", "red"])
    );
}

/// A mask selects a range of color: the range is written as the mask's
/// pixel math, which reads the three inputs the range reads as red, green
/// and blue. The range stays the mask's until its pixel math is written
/// by hand. A mask is grown by a number of pixels, which a picture saved
/// before masks could be grown reads as none.
#[test]
fn a_mask_selects_a_range_of_color_and_is_grown() {
    let names =
        |names: &[&str]| -> Vec<String> { names.iter().map(|name| name.to_string()).collect() };
    // The inputs a range starts with: red, green and blue; else the SHO
    // palette's; else Ha and OIII; else the first three.
    let starts = |channels: &[&str]| {
        document(channels)
            .starting_color_range()
            .map(|range| range.inputs.to_vec())
    };
    assert_eq!(
        starts(&["luminance", "red", "green", "blue"]),
        Some(names(&["red", "green", "blue"]))
    );
    assert_eq!(
        starts(&["ha", "oiii", "sii"]),
        Some(names(&["sii", "ha", "oiii"]))
    );
    assert_eq!(
        starts(&["oiii", "ha"]),
        Some(names(&["ha", "oiii", "oiii"]))
    );
    assert_eq!(starts(&["ha", "sii"]), Some(names(&["ha", "sii", "sii"])));
    assert_eq!(starts(&["luminance"]), None);

    let mut document = document(&["luminance", "red", "green", "blue", "ha"]);
    let id = document.add_mask(SharedMask::new(names(&["luminance"])));
    let range = document.starting_color_range().unwrap();
    document.set_mask_color(id, range.clone()).unwrap();
    let mask = document.mask(id).unwrap();
    assert_eq!(
        mask.pixel_math(),
        "near_hue(hue(red, green, blue), 240, 60, 15.0) * \
         within(saturation(red, green, blue), 0.15, 1.00, 0.075) * \
         within(max(red, green, blue), 0.25, 1.00, 0.050)"
    );
    assert_eq!(mask.inputs, names(&["red", "green", "blue"]));
    assert_eq!(mask.color_range(), Some(&range));
    // A name made from the inputs follows the range, and a name a person
    // gave stays.
    assert_eq!(mask.name, "Blue colors");
    let reds = ColorRange {
        hue: 350.0,
        width: 400.0,
        saturation: [0.9, 0.3],
        brightness: [0.0, f32::NAN],
        softness: 2.0,
        ..range.clone()
    };
    document.set_mask_color(id, reds).unwrap();
    let mask = document.mask(id).unwrap();
    // Every hue leaves the hue out, and the values are kept in range.
    assert_eq!(
        mask.pixel_math(),
        "within(saturation(red, green, blue), 0.30, 0.90, 0.300) * \
         within(max(red, green, blue), 0.00, 1.00, 0.200)"
    );
    assert_eq!(mask.name, "Colors by saturation");
    document.mask_mut(id).unwrap().name = "Background".to_string();
    document
        .set_mask_color(
            id,
            ColorRange {
                hue: 27.4,
                inputs: ["ha", "green", "blue"].map(str::to_string),
                ..range.clone()
            },
        )
        .unwrap();
    let mask = document.mask(id).unwrap();
    assert_eq!(mask.name, "Background");
    assert_eq!(mask.inputs, names(&["ha", "green", "blue"]));
    // A hue set to a tenth of a degree reaches the mask's math.
    assert!(
        mask.pixel_math()
            .starts_with("near_hue(hue(ha, green, blue), 27.4, 60, 15.0)"),
        "{}",
        mask.pixel_math()
    );
    assert_eq!(ColorRange::hue_name(28.0), "Orange");
    assert_eq!(ColorRange::hue_name(340.0), "Red");
    assert_eq!(ColorRange::hue_name(200.0), "Cyan");

    // Saved and read back, with its grow.
    document.mask_mut(id).unwrap().grow = -3.5;
    let read = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(read.mask(id), document.mask(id));
    assert!(read.mask(id).unwrap().color_range().is_some());

    // Pixel math written by hand, or inputs chosen, take the range's
    // place.
    let by_hand = document
        .mask(id)
        .unwrap()
        .pixel_math()
        .replace("240", "200");
    document.set_mask_expression(id, &by_hand).unwrap();
    assert_eq!(document.mask(id).unwrap().color_range(), None);
    document.set_mask_color(id, range.clone()).unwrap();
    document.mask_mut(id).unwrap().expression = None;
    assert_eq!(document.mask(id).unwrap().color_range(), None);

    // A range that names something that is not an input is refused, and
    // the mask stays as it was.
    let before = document.mask(id).unwrap().clone();
    let refused = document
        .set_mask_color(
            id,
            ColorRange {
                inputs: ["red", "nii", "blue"].map(str::to_string),
                ..range
            },
        )
        .unwrap_err();
    assert!(refused.starts_with("There is no input `nii`."), "{refused}");
    assert_eq!(document.mask(id), Some(&before));

    // A mask that is not grown is saved as it always was, and a picture
    // saved before masks could be grown reads with none.
    let plain = SharedMask::new(names(&["ha"]));
    let saved = serde_json::to_value(&plain).unwrap();
    assert!(saved.get("grow").is_none() && saved.get("by_color").is_none());
    let read: SharedMask = serde_json::from_value(saved).unwrap();
    assert_eq!((read.grow, read.by_color), (0.0, None));
}

/// Every pixel math template reads, names only the inputs it lists, and
/// is offered only to a document that has them.
#[test]
fn pixel_math_templates_read_and_are_offered_for_the_inputs_a_document_has() {
    use seiza_compose::pixel_math::{Expression, BENEATH, LUMINANCE, THIS_CHANNEL};
    for template in PIXEL_MATH_TEMPLATES {
        let expressions: Vec<&str> = match template.expressions {
            TemplateExpressions::Rgb(expression) => vec![expression],
            TemplateExpressions::Split(expressions) => expressions.to_vec(),
        };
        let mut named: Vec<String> = Vec::new();
        for source in expressions {
            let expression = Expression::parse(source)
                .unwrap_or_else(|error| panic!("{}: {error}", template.name));
            for name in expression.inputs() {
                if !BENEATH.contains(&name.as_str())
                    && name != THIS_CHANNEL
                    && name != LUMINANCE
                    && !named.contains(name)
                {
                    named.push(name.clone());
                }
            }
        }
        named.sort();
        let mut needs: Vec<String> = template.needs.iter().map(|name| name.to_string()).collect();
        needs.sort();
        assert_eq!(named, needs, "{}", template.name);
    }
    let mut broadband = document(&["red", "green", "blue"]);
    let names = |document: &Document| -> Vec<&str> {
        document
            .pixel_math_templates()
            .iter()
            .map(|template| template.name)
            .collect()
    };
    assert!(names(&broadband).contains(&"Saturation"));
    assert!(!names(&broadband).contains(&"Foraxx, SHO"));
    let mut narrowband = document(&["ha", "oiii", "sii"]);
    assert!(names(&narrowband).contains(&"Foraxx, SHO"));

    let add = |document: &mut Document| {
        let step = StepRecord::new(StepKind::Operation {
            operation: step_operations::PIXEL_MATH.to_string(),
            accepts: crate::image_steps::Accepts::Display,
            settings: starting_settings(step_operations::PIXEL_MATH),
        });
        let id = step.id;
        document.add_picture_step(step);
        id
    };
    let id = add(&mut narrowband);
    narrowband
        .use_pixel_math_template(id, "Foraxx, SHO")
        .unwrap();
    let settings = settings_of(&narrowband, id);
    assert!(pixel_math_is_split(&settings));
    assert_eq!(settings["blue"], "OIII");
    narrowband.use_pixel_math_template(id, "Invert").unwrap();
    let settings = settings_of(&narrowband, id);
    assert!(!pixel_math_is_split(&settings));
    assert_eq!(pixel_math_expressions(&settings), ["~t", "~t", "~t"]);
    // The split expressions are kept for a return to them.
    assert_eq!(settings["blue"], "OIII");
    let id = add(&mut broadband);
    let refused = broadband
        .use_pixel_math_template(id, "Foraxx, HOO")
        .unwrap_err();
    assert!(refused.starts_with("There is no input `ha`."), "{refused}");
    assert!(broadband.use_pixel_math_template(id, "Nothing").is_err());
}

/// A picture clips above white unless it is told to roll off, and the
/// choice is saved only when it is a roll-off.
#[test]
fn a_picture_clips_above_white_unless_it_rolls_off() {
    let mut document = document(&["ha", "oiii", "sii"]);
    assert_eq!(document.roll_off, None);
    assert!(!document.to_json().contains("roll_off"));
    document.set_roll_off(Some(0.1));
    assert_eq!(document.roll_off, Some(ROLL_OFF_KNEE.2));
    document.set_roll_off(Some(0.8));
    let read = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(read.roll_off, Some(0.8));
    document.set_roll_off(Some(f32::NAN));
    assert_eq!(document.roll_off, None);
}

#[test]
fn hdr_its_headroom_and_its_knee() {
    let document = document(&["ha", "oiii", "sii"]);
    assert!(document.headroom.is_none());
    let needs_hdr = refusal(&document, EditCommand::SetHeadroom { stops: 3.0 });
    assert!(needs_hdr.contains("Turn on HDR"), "{needs_hdr}");
    assert!(refusal(&document, EditCommand::SetKnee { knee: 0.5 }).contains("Turn on HDR"));

    let hdr = edited(&document, EditCommand::SetHdr { on: true }).unwrap();
    assert_eq!(hdr.headroom, Some(DEFAULT_HEADROOM));
    let more = edited(&hdr, EditCommand::SetHeadroom { stops: 99.0 }).unwrap();
    assert_eq!(more.headroom, Some(HEADROOM.3));
    let less = edited(&hdr, EditCommand::SetHeadroom { stops: 0.0 }).unwrap();
    assert_eq!(less.headroom, Some(HEADROOM.2));
    // Turning HDR on again keeps the headroom.
    assert_eq!(
        edited(&more, EditCommand::SetHdr { on: true })
            .unwrap()
            .headroom,
        more.headroom
    );
    let knee = edited(&hdr, EditCommand::SetKnee { knee: 0.1 }).unwrap();
    assert_eq!(knee.hdr_knee, Some(HDR_KNEE.2));
    let sdr = edited(&knee, EditCommand::SetHdr { on: false }).unwrap();
    assert!(sdr.headroom.is_none());
}

#[test]
fn a_recipe_and_a_palette_are_chosen_from_the_ones_that_fit() {
    let document = document(&["ha", "oiii", "sii"]);
    let inputs = document.inputs();
    let palettes = palettes_for(&inputs);
    let other = palettes
        .iter()
        .find(|palette| !document.uses_palette(palette))
        .unwrap();
    let chosen = edited(
        &document,
        EditCommand::ChoosePalette {
            name: other.name.to_string(),
        },
    )
    .unwrap();
    assert!(chosen.uses_palette(other));
    let unknown = refusal(
        &document,
        EditCommand::ChoosePalette {
            name: "Sepia".to_string(),
        },
    );
    assert!(
        unknown.contains("Sepia") && unknown.contains(palettes[0].name),
        "{unknown}"
    );

    let recipe = edited(
        &document,
        EditCommand::ChooseRecipe {
            name: "Narrowband".to_string(),
        },
    )
    .unwrap();
    assert_eq!(recipe.recipe.as_deref(), Some("Narrowband"));
    assert_eq!(recipe.parts().len(), 1);
    let no_fit = refusal(
        &document,
        EditCommand::ChooseRecipe {
            name: "LRGB".to_string(),
        },
    );
    assert!(no_fit.contains("Narrowband"), "{no_fit}");
    // A recipe that shows stars needs a star removal tool, which PSF
    // Studio adds and runs.
    let stars = refusal(
        &document,
        EditCommand::ChooseRecipe {
            name: "Narrowband with its own stars".to_string(),
        },
    );
    assert!(stars.contains("PSF Studio"), "{stars}");

    // A partial recipe is chosen by the same command. It changes only
    // what it is for: the Nebula part stays, and a luminance part joins
    // it.
    let partial = edited(
        &recipe,
        EditCommand::ChooseRecipe {
            name: "Hydrogen as luminance".to_string(),
        },
    )
    .unwrap();
    assert_eq!(partial.recipe.as_deref(), Some("Narrowband"));
    assert_eq!(partial.parts().len(), 2);
    assert_eq!(partial.parts()[0].id, recipe.parts()[0].id);
    // One the picture has already is refused, and so is one that shows
    // stars no tool has taken out.
    let twice = refusal(
        &partial,
        EditCommand::ChooseRecipe {
            name: "Hydrogen as luminance".to_string(),
        },
    );
    assert!(twice.contains("already has"), "{twice}");
    let stars = refusal(
        &recipe,
        EditCommand::ChooseRecipe {
            name: "Stars from Ha and OIII".to_string(),
        },
    );
    assert!(stars.contains("PSF Studio"), "{stars}");
    // The names of both kinds are listed for a name that fits neither.
    let no_fit = refusal(
        &recipe,
        EditCommand::ChooseRecipe {
            name: "LRGB".to_string(),
        },
    );
    assert!(
        no_fit.contains("Narrowband") && no_fit.contains("Hydrogen as luminance"),
        "{no_fit}"
    );
}

#[test]
fn a_mask_by_brightness_takes_its_numbers() {
    let document = document(&["ha", "oiii", "sii"]);
    let (mut document, step, layer) = with_tone(&document);
    let none = refusal(
        &document,
        EditCommand::SetRangeMask {
            of: layer,
            from: Some(0.2),
            to: None,
            softness: None,
        },
    );
    assert!(none.contains("no mask by brightness"), "{none}");
    document.layer_mut(layer).unwrap().mask = Some(MaskRecord::Range {
        low: 0.5,
        high: RANGE_BRIGHTEST,
        feather: 0.1,
    });
    // The mask is named by its layer, or by the layer's step.
    for of in [layer, step] {
        let set = edited(
            &document,
            EditCommand::SetRangeMask {
                of,
                from: Some(0.2),
                to: Some(0.8),
                softness: Some(9.0),
            },
        )
        .unwrap();
        let mask = set.layers().last().unwrap().mask.clone();
        assert_eq!(
            mask,
            Some(MaskRecord::Range {
                low: 0.2,
                high: 0.8,
                feather: RANGE_MAX_FEATHER,
            })
        );
    }
    // A number left out stays, and the top of To is the brightest.
    let top = edited(
        &document,
        EditCommand::SetRangeMask {
            of: layer,
            from: None,
            to: Some(1.0),
            softness: None,
        },
    )
    .unwrap();
    assert_eq!(
        top.layers().last().unwrap().mask,
        Some(MaskRecord::Range {
            low: 0.5,
            high: RANGE_BRIGHTEST,
            feather: 0.1,
        })
    );
    // In an HDR picture From and To go up to the picture's peak, so the
    // mask can select only what is brighter than white. To at the peak
    // is the brightest.
    let mut hdr = document.clone();
    hdr.headroom = Some(2.0);
    let peak = hdr.peak();
    assert!(peak > 1.5, "{peak}");
    let above = edited(
        &hdr,
        EditCommand::SetRangeMask {
            of: layer,
            from: Some(1.0),
            to: Some(1.2),
            softness: None,
        },
    )
    .unwrap();
    assert_eq!(
        above.layers().last().unwrap().mask,
        Some(MaskRecord::Range {
            low: 1.0,
            high: 1.2,
            feather: 0.1,
        })
    );
    let top = edited(
        &hdr,
        EditCommand::SetRangeMask {
            of: layer,
            from: Some(99.0),
            to: Some(f64::from(peak)),
            softness: None,
        },
    )
    .unwrap();
    assert_eq!(
        top.layers().last().unwrap().mask,
        Some(MaskRecord::Range {
            low: peak,
            high: RANGE_BRIGHTEST,
            feather: 0.1,
        })
    );
    assert_eq!(document.peak(), 1.0);
}

#[test]
fn a_refused_command_changes_nothing_and_an_unknown_one_says_what_there_is() {
    let document = document(&["ha", "oiii", "sii"]);
    let layer = document.layers()[0].id;
    let result = apply_edits(
        &document,
        vec![
            EditCommand::SetLayerOpacity {
                layer,
                opacity: 0.3,
            },
            EditCommand::SetHeadroom { stops: 2.0 },
        ],
    );
    assert!(result.is_err());

    let read = EditCommand::from_json(&json!({
        "command": "set_layer_opacity", "layer": layer, "opacity": 0.3,
    }))
    .unwrap();
    assert_eq!(
        read,
        EditCommand::SetLayerOpacity {
            layer,
            opacity: 0.3
        }
    );
    let crop = EditCommand::from_json(&json!({ "command": "crop", "angle": 3 }))
        .unwrap_err()
        .to_string();
    assert!(crop.contains("`crop`"), "{crop}");
    assert!(
        crop.contains("set_step_setting") && crop.contains("the crop"),
        "{crop}"
    );
    let unreadable = EditCommand::from_json(&json!({ "command": "set_hdr" }))
        .unwrap_err()
        .to_string();
    assert!(unreadable.contains("set_hdr"), "{unreadable}");
    // Every command is one a request can name.
    for command in [
        json!({ "command": "set_step_setting", "step": Uuid::nil(), "path": "a", "value": 1 }),
        json!({ "command": "set_step_enabled", "step": Uuid::nil(), "enabled": true }),
        json!({ "command": "set_step_opacity", "step": Uuid::nil(), "opacity": 1 }),
        json!({ "command": "set_layer_enabled", "layer": Uuid::nil(), "enabled": true }),
        json!({ "command": "set_layer_blend", "layer": Uuid::nil(), "blend": "add" }),
        json!({ "command": "add_picture_step", "operation": "Curves" }),
        json!({ "command": "remove_picture_step", "step": Uuid::nil() }),
        json!({ "command": "set_hdr", "on": true }),
        json!({ "command": "set_headroom", "stops": 2 }),
        json!({ "command": "set_knee", "knee": 0.7 }),
        json!({ "command": "choose_recipe", "name": "RGB" }),
        json!({ "command": "choose_palette", "name": "SHO" }),
        json!({ "command": "set_range_mask", "of": Uuid::nil(), "from": 0.1 }),
    ] {
        let read = EditCommand::from_json(&command).unwrap();
        assert_eq!(
            serde_json::to_value(&read).unwrap()["command"],
            command["command"]
        );
    }
}

#[test]
fn the_first_stretch_of_an_input_is_the_one_that_is_on() {
    let mut document = document(&["ha", "oiii", "sii"]);
    let first = stretch_of(&document, "ha");
    assert!(document.is_first_stretch(first));
    let band = document.step(first).unwrap().1.band.clone();
    let mut later = StepRecord::new(StepKind::Operation {
        operation: flow_operations::STRETCH.to_string(),
        accepts: crate::image_steps::Accepts::Linear,
        settings: document.new_stretch_settings(band.as_deref()),
    });
    later.band = band;
    let second = later.id;
    document
        .insert_step(StageKind::Stretch, usize::MAX, later)
        .unwrap();
    assert!(document.is_first_stretch(first));
    assert!(!document.is_first_stretch(second));
    // A layered kind is not offered for the later stretch.
    let layered = refusal(
        &document,
        EditCommand::SetStepSetting {
            step: second,
            path: "model/type".to_string(),
            value: json!("layered"),
        },
    );
    assert!(layered.contains("model/type"), "{layered}");
    document.set_step_enabled(first, false);
    assert!(document.is_first_stretch(second));
}

/// An id a request gives a new step or its layer is refused when any row
/// of the picture has it: a step, a layer or a mask.
#[test]
fn a_picture_step_is_not_added_under_an_id_the_picture_has() {
    let mut document = document(&["ha", "oiii", "sii"]);
    let mask = document.add_mask(SharedMask::new(vec!["ha".to_string()]));
    let a_step = stretch_of(&document, "ha");
    let a_layer = document.layers()[0].id;
    let add = |step: Uuid, layer: Uuid| EditCommand::AddPictureStep {
        operation: step_operations::TONE.to_string(),
        step: Some(step),
        layer: Some(layer),
    };
    let taken = [
        // The new layer's id is a step's, a layer's or a mask's.
        add(Uuid::new_v4(), a_step),
        add(Uuid::new_v4(), a_layer),
        add(Uuid::new_v4(), mask),
        // The new step's id is.
        add(a_step, Uuid::new_v4()),
        add(a_layer, Uuid::new_v4()),
        add(mask, Uuid::new_v4()),
    ];
    for command in taken {
        let words = match edited(&document, command.clone()) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("{command:?} was applied"),
        };
        assert!(words.contains("already"), "{words}");
    }
    let one = Uuid::new_v4();
    assert!(refusal(&document, add(one, one)).contains("already"));
    assert!(edited(&document, add(Uuid::new_v4(), Uuid::new_v4())).is_ok());
}

/// A run's measured stars replace the ones a mask of saturated stars
/// showed, and keep what a person painted; a stack in another set of
/// stacks reads its own mask under the name the set gives it.
#[test]
fn saturated_stars_are_shown_as_a_mask_that_keeps_its_touch_ups() {
    let mut document = document(&["ha", "red", "red.2"]);
    let masks = document.masks().len();
    assert!(
        !document.show_saturated_stars(&std::collections::BTreeMap::from([(
            "ha".to_string(),
            Vec::new()
        )]))
    );
    assert_eq!(document.masks().len(), masks, "no mask of no stars");
    let star = |x: f64| {
        crate::saturated_stars::SaturatedStar {
            x,
            y: 20.0,
            radius: 10.0,
        }
        .stroke()
    };
    let measured = |input: &str, stars: Vec<Stroke>| {
        std::collections::BTreeMap::from([(input.to_string(), stars)])
    };
    assert!(document.show_saturated_stars(&measured("red", vec![star(10.0)])));
    let id = document.masks().last().unwrap().id;
    assert_eq!(document.mask(id).unwrap().name, "Saturated stars of R");
    assert!(document.touch_up_mask(id, star(50.0)));
    assert!(!document.show_saturated_stars(&measured("red", vec![star(10.0)])));
    assert!(document.show_saturated_stars(&measured("red", vec![star(30.0)])));
    let mask = document.mask(id).unwrap();
    assert_eq!(mask.strokes().count(), 2);
    assert_eq!(mask.touch_ups.len(), 1);
    assert_eq!(
        document
            .saturated_star_touch_ups()
            .keys()
            .collect::<Vec<_>>(),
        ["red"]
    );

    document.show_saturated_stars(&measured("red.2", vec![star(40.0)]));
    let second = document.masks().last().unwrap().id;
    assert!(document.touch_up_mask(second, star(60.0)));
    let set = document.for_stack_set(2, &["red"]);
    assert_eq!(
        set.saturated_star_touch_ups().keys().collect::<Vec<_>>(),
        ["red"],
        "set 2 reads red.2's mask as its red"
    );
    assert_eq!(
        set.saturated_star_touch_ups()["red"],
        document.mask(second).unwrap().touch_ups
    );
}

/// A mask of the catalog's objects is named for them until a person names
/// it, and its ellipse is half covered at the object's own edge.
#[test]
fn a_mask_of_objects_covers_the_ones_chosen() {
    let object = |name: &str, center: [f32; 2]| crate::sky_objects::SkyObject {
        id: name.into(),
        name: name.into(),
        common_name: String::new(),
        kind: "galaxy".into(),
        center,
        radii: [40.0, 20.0],
        rotation: std::f32::consts::FRAC_PI_2,
        outlines: Vec::new(),
        discs: Vec::new(),
    };
    let mut mask = SharedMask::of_object(&object("A", [100.0, 100.0]));
    assert_eq!(mask.name, "A");
    assert!(mask.is_placed());
    // How much of a point the parts cover together.
    let covered = |mask: &SharedMask, at: [f32; 2]| {
        mask.added_parts()
            .iter()
            .fold(0.0, |value, part| part.painted(value, part.coverage(at)))
    };
    // Turned by a right angle, the long axis lies up and down.
    for softness in [0.0, 0.5, 1.0] {
        mask.objects.as_mut().unwrap().softness = softness;
        assert_eq!(covered(&mask, [100.5, 100.5]), 1.0);
        assert_eq!(covered(&mask, [100.5, 190.0]), 0.0);
        if softness > 0.0 {
            for edge in [[100.5, 140.5], [80.5, 100.5]] {
                let half = covered(&mask, edge);
                assert!((half - 0.5).abs() < 0.01, "{softness} {edge:?} {half}");
            }
        }
    }
    // A smaller mask covers the core alone.
    mask.objects.as_mut().unwrap().size = 0.5;
    assert_eq!(covered(&mask, [100.5, 140.5]), 0.0);

    let second = object("B", [300.0, 100.0]);
    mask.toggle_object(&second);
    assert_eq!(mask.name, "A and 1 more");
    assert_eq!(covered(&mask, [300.5, 100.5]), 1.0);
    mask.name = "Both galaxies".into();
    mask.toggle_object(&second);
    assert_eq!(mask.name, "Both galaxies", "a name a person gave stays");
    assert_eq!(covered(&mask, [300.5, 100.5]), 0.0);

    // A touch-up takes part of an object away again.
    mask.touch_ups.push(Stroke {
        points: vec![[100.0, 100.0]],
        radius: 5.0,
        hardness: 1.0,
        mode: StrokeMode::Subtract,
        opacity: None,
    });
    assert_eq!(mask.removed_parts().len(), 1);

    // An outline is drawn as discs, which the mask keeps in its place.
    let outlined = crate::sky_objects::SkyObject {
        outlines: vec![vec![[0.0, 0.0], [80.0, 0.0], [80.0, 80.0], [0.0, 80.0]]],
        ..object("C", [40.0, 40.0])
    };
    let mask = SharedMask::of_object(&outlined);
    let kept = &mask.objects.as_ref().unwrap().objects[0];
    assert!(kept.outlines.is_empty() && !kept.discs.is_empty());
    assert_eq!(covered(&mask, [40.0, 40.0]), 1.0);
    let saved = serde_json::to_string(&mask).unwrap();
    assert_eq!(serde_json::from_str::<SharedMask>(&saved).unwrap(), mask);
    // A mask with none saves nothing about objects.
    let plain = serde_json::to_value(SharedMask::new(vec!["ha".into()])).unwrap();
    assert!(plain.get("objects").is_none());
}

/// A document with a Pixel math step on the picture, and the step.
fn with_pixel_math(document: &Document) -> (Document, Uuid) {
    let (document, applied) = apply_edits(
        document,
        vec![EditCommand::AddPictureStep {
            operation: step_operations::PIXEL_MATH.to_string(),
            step: None,
            layer: None,
        }],
    )
    .unwrap();
    let EditCommand::AddPictureStep {
        step: Some(step), ..
    } = applied[0]
    else {
        panic!("the applied command has the ids it made");
    };
    (document, step)
}

/// A Pixel math step is added and written through its controls: one
/// expression for red, green and blue or one for each, and what happens to
/// a result outside the picture's range. Each mode keeps what was written
/// in it.
#[test]
fn a_pixel_math_step_is_written_through_its_controls() {
    let (document, step) = with_pixel_math(&document(&["ha", "oiii", "sii"]));
    let set = |document: &Document, path: &str, value: Value| {
        edited(
            document,
            EditCommand::SetStepSetting {
                step,
                path: path.to_string(),
                value,
            },
        )
    };
    let shown = |document: &Document| -> Vec<String> {
        shown_controls(
            step_operations::PIXEL_MATH,
            &settings_of(document, step),
            &document.control_context(step),
        )
        .into_iter()
        .map(|control| control.label)
        .collect()
    };
    assert_eq!(
        shown(&document),
        ["Expressions", "Red, green and blue", "Result"]
    );

    let one = set(&document, "rgb", json!("  ~t ")).unwrap();
    let settings = settings_of(&one, step);
    assert_eq!(settings["rgb"], "~t");
    assert_eq!(pixel_math_expressions(&settings), ["~t", "~t", "~t"]);
    // A channel's own expression is not a control while one expression is
    // for all three.
    let refused = set(&one, "red", json!("r")).unwrap_err().to_string();
    assert!(refused.contains("does not apply"), "{refused}");

    let split = set(&one, "mode", json!("split")).unwrap();
    assert_eq!(
        shown(&split),
        ["Expressions", "Red", "Green", "Blue", "Result"]
    );
    let split = set(&split, "blue", json!("OIII ^ ~OIII")).unwrap();
    let settings = settings_of(&split, step);
    assert_eq!(
        pixel_math_expressions(&settings),
        ["r", "g", "OIII ^ ~OIII"]
    );
    assert_eq!(settings["rgb"], "~t");
    let back = set(&split, "mode", json!("rgb")).unwrap();
    let settings = settings_of(&back, step);
    assert_eq!(pixel_math_expressions(&settings), ["~t", "~t", "~t"]);
    assert_eq!(settings["blue"], "OIII ^ ~OIII");

    assert!(!pixel_math_rescales(&settings_of(&split, step)));
    let rescaled = set(&split, "result", json!("rescale")).unwrap();
    assert!(pixel_math_rescales(&settings_of(&rescaled, step)));
}

/// An expression that does not read as pixel math, or names something the
/// picture lacks, is refused with what is wrong, and the step is left as
/// it was.
#[test]
fn a_pixel_math_expression_that_cannot_run_is_refused() {
    let (document, step) = with_pixel_math(&document(&["ha", "oiii", "sii"]));
    let refused = |value: Value| {
        refusal(
            &document,
            EditCommand::SetStepSetting {
                step,
                path: "rgb".to_string(),
                value,
            },
        )
    };
    assert!(!refused(json!("min(t,")).is_empty());
    let unknown = refused(json!("t * luminance_of_nothing"));
    assert!(
        unknown.contains("There is no input `luminance_of_nothing`"),
        "{unknown}"
    );
    assert!(unknown.contains("ha, oiii, sii"), "{unknown}");
    let number = refused(json!(3));
    assert!(number.contains("takes an expression as text"), "{number}");
    let mode = refusal(
        &document,
        EditCommand::SetStepSetting {
            step,
            path: "mode".to_string(),
            value: json!("both"),
        },
    );
    assert!(mode.contains("takes one of rgb, split"), "{mode}");
}

/// A Pixel math step saved before it had a mode holds an expression for
/// each channel, and its controls show it as split.
#[test]
fn a_pixel_math_step_without_a_mode_shows_as_split() {
    let (mut document, step) = with_pixel_math(&document(&["red", "green", "blue"]));
    document.set_step_settings(step, json!({ "red": "g", "green": "g", "blue": "b" }));
    let settings = settings_of(&document, step);
    let context = document.control_context(step);
    let controls = shown_controls(step_operations::PIXEL_MATH, &settings, &context);
    let value = |id: &str| {
        let control = controls.iter().find(|control| control.id == id).unwrap();
        control_value(step_operations::PIXEL_MATH, &settings, control, &context)
    };
    assert_eq!(value("mode"), "split");
    assert_eq!(value("red"), "g");
    assert_eq!(value("result"), "computed");
    assert!(controls.iter().all(|control| control.id != "rgb"));
}

/// A template is written into a Pixel math step by its name. One whose
/// inputs the picture lacks is refused with the templates that fit.
#[test]
fn a_pixel_math_template_is_used_by_its_name() {
    let broadband = document(&["red", "green", "blue"]);
    let (narrowband, step) = with_pixel_math(&document(&["ha", "oiii", "sii"]));
    let used = |name: &str| {
        edited(
            &narrowband,
            EditCommand::UsePixelMathTemplate {
                step,
                name: name.to_string(),
            },
        )
    };
    let inverted = used("Invert").unwrap();
    assert_eq!(
        pixel_math_expressions(&settings_of(&inverted, step)),
        ["~t", "~t", "~t"]
    );
    let (broadband, step) = with_pixel_math(&broadband);
    let refused = refusal(
        &broadband,
        EditCommand::UsePixelMathTemplate {
            step,
            name: "Foraxx, SHO".to_string(),
        },
    );
    assert!(
        refused.contains("No pixel math template `Foraxx, SHO` fits"),
        "{refused}"
    );
    assert!(refused.contains("Invert"), "{refused}");
    // The command reads from a request, and a video lists no settings for
    // the step.
    let read = EditCommand::from_json(&json!({
        "command": "use_pixel_math_template", "step": step, "name": "Invert",
    }))
    .unwrap();
    assert!(matches!(read, EditCommand::UsePixelMathTemplate { .. }));
    assert!(broadband.step_settings(step).is_empty());
}
