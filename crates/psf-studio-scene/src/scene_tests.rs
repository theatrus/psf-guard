//! Tests of how a scene is built from a document.

#[test]
fn the_layers_of_a_luminance_group_are_lit_and_hidden_ones_show_nothing() {
    use super::{shown_and_lit, Layer, Mark};
    use seiza_compose::picture::Blend;
    let band = |band: usize, blend: Blend, opacity: f32| Layer {
        mark: Mark::Layer,
        clip: None,
        computed: None,
        band,
        color: [1.0; 3],
        opacity,
        blend,
        curve: 0.0,
        blended: None,
        mask: None,
        adjustment: None,
        own: false,
        working: false,
        range: None,
    };
    let mark = |mark: Mark, blend: Blend, opacity: f32| Layer {
        mark,
        ..band(0, blend, opacity)
    };
    let layers = [
        // Three colors, one of them hidden.
        band(1, Blend::Add, 1.0),
        band(2, Blend::Add, 1.0),
        band(3, Blend::Add, 0.0),
        // A group that gives its luminance, of two layers.
        mark(Mark::GroupBegin, Blend::Normal, 1.0),
        band(4, Blend::Add, 1.0),
        Layer {
            blended: Some((6, 0.5)),
            ..band(5, Blend::Normal, 1.0)
        },
        mark(Mark::GroupEnd, Blend::Luminance, 1.0),
        // A hidden group, a layer that gives its own luminance, and one
        // adjustment, which shows no channel.
        mark(Mark::GroupBegin, Blend::Normal, 1.0),
        band(7, Blend::Add, 1.0),
        mark(Mark::GroupEnd, Blend::Screen, 0.0),
        band(8, Blend::Luminance, 1.0),
        Layer {
            adjustment: Some((crate::canvas::Adjustment::Exposure, 1.0)),
            ..band(9, Blend::Normal, 1.0)
        },
    ];
    let (shown, lit) = shown_and_lit(&layers);
    assert_eq!(shown, [1, 2, 4, 5, 6, 8]);
    assert_eq!(lit, [4, 5, 6, 8]);
}

#[test]
fn a_ghs_stretch_s_hdr_sliders_show_what_is_drawn_before_they_are_set() {
    use super::{ghs_hdr_value, new_stretch, GHS_HEADROOM_START, GHS_HEADROOM_STRENGTH};
    let mut model = new_stretch("ghs");
    // A new stretch has no HDR settings of its own, so a document from
    // before they existed and a new one are drawn alike.
    assert!(model.get(GHS_HEADROOM_START).is_none());
    assert!(model.get(GHS_HEADROOM_STRENGTH).is_none());
    assert_eq!(ghs_hdr_value(&model, GHS_HEADROOM_STRENGTH, 0.75), 1.0);
    // The start shown is the brightness where the curve reaches the
    // picture's knee.
    let start = ghs_hdr_value(&model, GHS_HEADROOM_START, 0.75);
    let curve = seiza_stretch::StretchConfig {
        model: serde_json::from_value(model.clone()).unwrap(),
        color_strategy: Default::default(),
        max_analysis_samples: 1,
    }
    .resolve_explicit(1)
    .unwrap()
    .curves()[0];
    assert!((curve.map(start as f32) - 0.75).abs() < 1e-4, "{start}");
    // With no stretch factor the curve is linear.
    model["stretch_factor"] = 0.0.into();
    assert!((ghs_hdr_value(&model, GHS_HEADROOM_START, 0.6) - 0.6).abs() < 1e-9);
    // Once set, the sliders show the settings.
    model[GHS_HEADROOM_START] = 0.4.into();
    model[GHS_HEADROOM_STRENGTH] = 0.5.into();
    assert_eq!(ghs_hdr_value(&model, GHS_HEADROOM_START, 0.75), 0.4);
    assert_eq!(ghs_hdr_value(&model, GHS_HEADROOM_STRENGTH, 0.75), 0.5);
}

#[test]
fn a_sky_floor_takes_the_sky_to_black_and_keeps_white() {
    use seiza_stretch::{StretchAnalysis, StretchConfig};
    assert!(super::sky_floor_stage(0.0).is_none());
    let model = super::sky_floor_stage(0.1).unwrap();
    let samples: Vec<f32> = (0..1000).map(|at| at as f32 / 999.0).collect();
    let analysis = StretchAnalysis::analyze(&samples, 1, samples.len()).unwrap();
    let plan = StretchConfig {
        model,
        color_strategy: Default::default(),
        max_analysis_samples: samples.len(),
    }
    .resolve(&analysis)
    .unwrap();
    let curve = plan.curves()[0];
    assert_eq!(curve.map(0.05), 0.0);
    assert_eq!(curve.map(0.1), 0.0);
    assert!((curve.map(0.55) - 0.5).abs() < 1e-5);
    assert!((curve.map(1.0) - 1.0).abs() < 1e-6);
}

#[test]
fn a_groups_stars_are_reduced_together_unless_a_layer_has_its_own_amount() {
    use super::{flow_document, star_reduction};
    use crate::studio_model::{LayerRecord, LayerSource};
    let mut document = flow_document(&["red".into(), "green".into()]);
    let mut group = LayerRecord::new("RGB stars", LayerSource::Group);
    let band = |name: &str, band: &str| {
        let mut layer = LayerRecord::new(
            name,
            LayerSource::Band {
                band: band.to_string(),
            },
        );
        layer.group = Some(group.id);
        layer
    };
    let red = band("R stars", "red@stars");
    let green = band("G stars", "green@stars");
    let nebula = band("Red", "red");
    group.star_reduction = 0.75;
    // The group goes in first: a layer whose group is not in the stack
    // is a member of none.
    for (at, layer) in [group, nebula.clone(), red.clone(), green.clone()]
        .into_iter()
        .enumerate()
    {
        document.insert_layer(at, layer).expect("a layer");
    }
    let stars = vec!["red@stars".to_string(), "green@stars".to_string()];
    // The group's amount, with every stars input of the group.
    assert_eq!(star_reduction(&document, &red), Some((0.75, stars.clone())));
    assert_eq!(star_reduction(&document, &green), Some((0.75, stars)));
    // Only stars a tool took out of an input are reduced.
    assert_eq!(star_reduction(&document, &nebula), None);
    // A layer's own amount is used alone, with its own input.
    let own = LayerRecord {
        star_reduction: 0.25,
        ..red
    };
    assert_eq!(
        star_reduction(&document, &own),
        Some((0.25, vec!["red@stars".to_string()]))
    );
}

#[test]
fn range_masks_are_drawn_on_layers_and_on_picture_steps() {
    use super::{flow_document, scene, Bands};
    use crate::studio_model::{LayerSource, MaskRecord, Place, StepKind, StepRecord};
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = flow_document(&inputs);
    let adjustments: Vec<_> = document
        .layers()
        .iter()
        .filter(|layer| layer.source.is_adjustment())
        .map(|layer| layer.id)
        .collect();
    for id in adjustments {
        document.remove_layer(id);
    }
    let range = MaskRecord::Range {
        low: 0.2,
        high: 0.7,
        feather: 0.05,
    };
    let band = document
        .layers()
        .iter()
        .find(|layer| matches!(layer.source, LayerSource::Band { .. }))
        .map(|layer| layer.id)
        .unwrap();
    document.layer_mut(band).unwrap().mask = Some(range.clone());
    let tone = StepRecord::new(StepKind::Operation {
        operation: crate::tone_step::OPERATION.to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: crate::tone_step::new_settings(),
    });
    let tone_layer = document.add_picture_step(tone);
    document.layer_mut(tone_layer).unwrap().mask = Some(range);
    let mut bands = Bands::default();
    bands.names = inputs.to_vec();
    bands.tile_band = vec![0, 1];
    bands.steps = vec![Vec::new(), Vec::new()];
    let (drawn, _) = scene(
        &document,
        &bands,
        &Place::Final.view(),
        0,
        None,
        &mut crate::output_stretch::ResolvedChains::default(),
        &[],
    );
    let expected = seiza_compose::picture::RangeMask {
        low: 0.2,
        high: 0.7,
        feather: 0.05,
    };
    assert!(
        drawn.omitted.iter().all(|words| !words.contains("range")),
        "{:?}",
        drawn.omitted
    );
    assert!(drawn
        .layers
        .iter()
        .any(|layer| layer.range == Some(expected)));
    assert_eq!(drawn.finish.len(), 1);
    assert_eq!(drawn.finish[0].range, Some(expected));
}

#[test]
fn a_picture_step_on_top_is_a_finish_step_and_beneath_a_layer_one() {
    use super::{flow_document, scene, Bands};
    use crate::canvas::Mark;
    use crate::studio_model::{Place, StepKind, StepRecord, Stroke, StrokeMode};
    use seiza_compose::picture::FinishKind;
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = flow_document(&inputs);
    // Only the input layers, with nothing on the picture.
    let adjustments: Vec<_> = document
        .layers()
        .iter()
        .filter(|layer| layer.source.is_adjustment())
        .map(|layer| layer.id)
        .collect();
    for id in adjustments {
        document.remove_layer(id);
    }
    let mut bands = Bands::default();
    bands.names = inputs.to_vec();
    bands.tile_band = vec![0, 1];
    bands.steps = vec![Vec::new(), Vec::new()];
    let draw = |document: &crate::studio_model::Document| {
        scene(
            document,
            &bands,
            &Place::Final.view(),
            0,
            None,
            &mut crate::output_stretch::ResolvedChains::default(),
            &[],
        )
        .0
    };
    let tone = StepRecord::new(StepKind::Operation {
        operation: crate::tone_step::OPERATION.to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: crate::tone_step::new_settings(),
    });
    let tone_layer = document.add_picture_step(tone);
    let on_top = draw(&document);
    assert!(matches!(on_top.finish[..], [ref step] if matches!(step.kind, FinishKind::Tone(_))));
    assert!(!on_top
        .layers
        .iter()
        .any(|layer| matches!(layer.mark, Mark::Step(_))));

    // Under a Curves layer, the Tone changes only the layers beneath it.
    let curves = document.add_picture_step(super::operation(
        "Curves",
        crate::image_steps::Accepts::Display,
    ));
    let beneath = draw(&document);
    assert!(beneath.finish.is_empty());
    let marked: Vec<_> = beneath
        .layers
        .iter()
        .filter_map(|layer| match layer.mark {
            Mark::Step(index) => Some(&beneath.steps[index]),
            _ => None,
        })
        .collect();
    assert!(matches!(marked[..], [FinishKind::Tone(_)]));

    // A heal on top is a Finish step; beneath another layer it is a step
    // layer, which Seiza draws in stages.
    let heal = StepRecord::new(StepKind::Heal {
        matched: None,
        stroke: Stroke {
            points: vec![[10.0, 10.0]],
            radius: 4.0,
            hardness: 0.5,
            mode: StrokeMode::Add,
            opacity: None,
        },
        offset: [8, 0],
        shift: vec![0.0; 3],
    });
    let heal_layer = document.add_picture_step(heal);
    let healed = draw(&document);
    assert!(
        matches!(healed.finish[..], [ref step] if matches!(step.kind, FinishKind::Heal { .. }))
    );
    let at = document
        .layers()
        .iter()
        .position(|layer| layer.id == curves)
        .unwrap();
    document.place_layer(heal_layer, at, None);
    let under = draw(&document);
    assert!(under.finish.is_empty());
    assert!(
        !under.omitted.iter().any(|words| words.contains("heal")),
        "{:?}",
        under.omitted
    );
    assert!(under.layers.iter().any(|layer| matches!(
        layer.mark,
        Mark::Step(index) if matches!(under.steps[index], FinishKind::Heal { .. })
    )));
    // With a mask of its layer, it is limited by that mask too: Seiza
    // works out a staged step's whole cover.
    document.layer_mut(heal_layer).unwrap().mask = Some(crate::studio_model::MaskRecord::Painted(
        crate::studio_model::PaintedMask {
            strokes: vec![Stroke {
                points: vec![[12.0, 12.0]],
                radius: 6.0,
                hardness: 0.5,
                mode: StrokeMode::Add,
                opacity: None,
            }],
            ..Default::default()
        },
    ));
    let masked = draw(&document);
    assert!(masked.omitted.iter().all(|words| !words.contains("heal")));
    assert!(masked.layers.iter().any(|layer| matches!(
        layer.mark,
        Mark::Step(index) if matches!(masked.steps[index], FinishKind::Heal { .. })
    ) && layer.clip.is_some()));
    // The hidden layer's step is drawn nowhere.
    document.layer_mut(tone_layer).unwrap().visible = false;
    let hidden = draw(&document);
    assert!(!hidden
        .steps
        .iter()
        .any(|kind| matches!(kind, FinishKind::Tone(_))));
}

/// A tool's image that covers the stack leaves nothing behind that
/// pointed at the layers it replaced: an own adjustment behind a shared
/// mask on a layer beneath it gets no mask on the tool's image.
#[test]
fn a_tool_image_over_the_stack_drops_the_shared_masks_beneath_it() {
    use super::{flow_document, operation, scene, Bands};
    use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
    use crate::studio_model::{tool_step, LayerSource, MaskRecord, Place, SharedMask};
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = flow_document(&inputs);
    let mask = document.add_mask(SharedMask::new(vec!["ha".to_string()]));
    // The last band layer, so its entry sits past the tool image's three.
    let band = document
        .layers()
        .iter()
        .rev()
        .find(|layer| matches!(layer.source, LayerSource::Band { .. }))
        .map(|layer| layer.id)
        .unwrap();
    let mut curves = operation("Curves", crate::image_steps::Accepts::Display);
    curves.mask = Some(MaskRecord::Shared {
        mask,
        inverted: false,
    });
    document.insert_layer_step(band, curves).unwrap();
    let removal = tool_step(serde_json::json!({ "provider": "sxt" }));
    let removal_id = removal.id;
    document.add_picture_step(removal);
    let mut bands = Bands::default();
    bands.names = inputs.to_vec();
    bands.tile_band = vec![0, 1];
    bands.steps = vec![Vec::new(), Vec::new()];
    let planes: Vec<std::sync::Arc<DerivedPlane>> = [false, true]
        .into_iter()
        .flat_map(|stars| (0..3).map(move |channel| (stars, channel)))
        .map(|(stars, channel)| {
            std::sync::Arc::new(DerivedPlane::of_samples(
                DerivedKey {
                    kind: DerivedKind::Tool {
                        step: removal_id,
                        channel,
                        stars,
                    },
                    bands: Vec::new(),
                    states: Vec::new(),
                    range: (0.0, 1.0),
                },
                16,
                16,
                vec![0.5; 256],
                1,
            ))
        })
        .collect();
    let bands = bands.with_derived(&planes);
    let (drawn, _) = scene(
        &document,
        &bands,
        &Place::Final.view(),
        0,
        None,
        &mut crate::output_stretch::ResolvedChains::default(),
        &[],
    );
    assert!(
        drawn.layers.iter().all(|layer| layer.computed.is_none()),
        "a layer of the tool's image took a shared mask from beneath it"
    );
}

/// Steps at the top of the stack are drawn as Finish steps, but they are
/// still part of the combined picture an output stretch is resolved from.
#[test]
fn the_combined_picture_keeps_steps_moved_off_the_top_of_the_stack() {
    use super::{flow_document, scene, Bands};
    use crate::studio_model::Place;
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = flow_document(&inputs);
    let adjustments: Vec<_> = document
        .layers()
        .iter()
        .filter(|layer| layer.source.is_adjustment())
        .map(|layer| layer.id)
        .collect();
    for id in adjustments {
        document.remove_layer(id);
    }
    document.add_picture_step(crate::studio_model::StepRecord::new(
        crate::studio_model::StepKind::Operation {
            operation: crate::tone_step::OPERATION.to_string(),
            accepts: crate::image_steps::Accepts::Display,
            settings: crate::tone_step::new_settings(),
        },
    ));
    let mut bands = Bands::default();
    bands.names = inputs.to_vec();
    bands.tile_band = vec![0, 1];
    bands.steps = vec![Vec::new(), Vec::new()];
    let (drawn, _) = scene(
        &document,
        &bands,
        &Place::Final.view(),
        0,
        None,
        &mut crate::output_stretch::ResolvedChains::default(),
        &[],
    );
    assert!(
        !drawn.finish.is_empty(),
        "the Tone step is drawn as a Finish step"
    );
    assert_eq!(drawn.combined(&[]).finish.len(), drawn.finish.len());
}

/// A document of H-alpha and OIII with nothing on the picture, and its
/// bands.
fn bare_document() -> (crate::studio_model::Document, super::Bands) {
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = super::flow_document(&inputs);
    let adjustments: Vec<_> = document
        .layers()
        .iter()
        .filter(|layer| layer.source.is_adjustment())
        .map(|layer| layer.id)
        .collect();
    for id in adjustments {
        document.remove_layer(id);
    }
    let mut bands = super::Bands::default();
    bands.names = inputs.to_vec();
    bands.tile_band = vec![0, 1];
    bands.steps = vec![Vec::new(), Vec::new()];
    (document, bands)
}

fn picture_step(operation: &str, settings: serde_json::Value) -> crate::studio_model::StepRecord {
    crate::studio_model::StepRecord::new(crate::studio_model::StepKind::Operation {
        operation: operation.to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings,
    })
}

/// The output stretches on top are resolved from samples of the picture
/// beneath the first of them, not from samples they are already in; a
/// Tone step above them is left out of the samples as well.
#[test]
fn the_picture_is_sampled_beneath_the_first_stretch_on_top() {
    use super::{new_stretch, sampled_scene, scene};
    use crate::canvas::Mark;
    use crate::studio_model::{flow_operations, MaskRecord, Place, SharedMask};
    use seiza_compose::picture::FinishKind;
    let (mut document, bands) = bare_document();
    let tone = || {
        picture_step(
            crate::tone_step::OPERATION,
            crate::tone_step::new_settings(),
        )
    };
    let stretch = |kind: &str| {
        picture_step(
            flow_operations::OUTPUT_STRETCH,
            serde_json::json!({ "model": new_stretch(kind), "color_strategy": "linked" }),
        )
    };
    // Tone, then GHS and an automatic stretch, then Tone again.
    document.add_picture_step(tone());
    document.add_picture_step(stretch("ghs"));
    document.add_picture_step(stretch("auto-mtf"));
    let top = document.add_picture_step(tone());
    let draw = |document: &crate::studio_model::Document| {
        scene(
            document,
            &bands,
            &Place::Final.view(),
            0,
            None,
            &mut Default::default(),
            &[],
        )
        .0
    };
    let sampled = |document: &crate::studio_model::Document| {
        sampled_scene(document, &bands, 0, &mut Default::default(), &[]).0
    };
    let kinds = |steps: &[seiza_compose::picture::FinishStep]| -> Vec<&'static str> {
        steps
            .iter()
            .map(|step| match step.kind {
                FinishKind::Tone(_) => "tone",
                FinishKind::Stretch(_) => "stretch",
                _ => "other",
            })
            .collect()
    };
    // The automatic stretch waits for samples; the rest are drawn.
    let drawn = draw(&document);
    assert_eq!(kinds(&drawn.finish), ["tone", "stretch", "tone"]);
    // The samples hold the first Tone alone: the stretches and the Tone
    // above them are left out.
    assert_eq!(kinds(&drawn.combined(&[]).finish), ["tone"]);
    assert_eq!(kinds(&sampled(&document).combined(&[]).finish), ["tone"]);

    // Behind a shared mask, the top Tone is drawn in the stack, and so
    // are the steps beneath it. The sampled scene ends at the first
    // stretch.
    let mask = document.add_mask(SharedMask::new(vec!["ha".to_string()]));
    document.layer_mut(top).unwrap().mask = Some(MaskRecord::Shared {
        mask,
        inverted: false,
    });
    let marked = |scene: &super::Scene| -> Vec<&'static str> {
        scene
            .layers
            .iter()
            .filter_map(|layer| match layer.mark {
                Mark::Step(index) => Some(match scene.steps[index] {
                    FinishKind::Tone(_) => "tone",
                    FinishKind::Stretch(_) => "stretch",
                    _ => "other",
                }),
                _ => None,
            })
            .collect()
    };
    let drawn = draw(&document);
    assert_eq!(marked(&drawn), ["tone", "stretch", "tone"]);
    assert_eq!(marked(&sampled(&document)), ["tone"]);
}

/// The id of the sampled picture follows the bands' samples, the
/// narrowband balance and the planes worked out from the whole image.
#[test]
fn the_picture_id_follows_samples_balance_and_planes() {
    let mut scene = super::Scene::default();
    let id = |scene: &super::Scene, bands_generation: u64| {
        scene.picture_id(1, bands_generation, &[], None)
    };
    let first = id(&scene, 0);
    assert_ne!(first, id(&scene, 1));
    scene.balance = vec![(1, 0.1, 0.25)];
    let balanced = id(&scene, 0);
    assert_ne!(first, balanced);
    scene.planes = std::sync::Arc::new(vec![(
        crate::derived::DerivedKey {
            kind: crate::derived::DerivedKind::File {
                layer: uuid::Uuid::nil(),
                channel: 0,
            },
            bands: Vec::new(),
            states: Vec::new(),
            range: (0.0, 1.0),
        },
        4,
    )]);
    assert_ne!(balanced, id(&scene, 0));
}

/// A layer whose shared mask cannot be drawn is left out with its
/// mask's touch-ups: they are not uploaded.
#[test]
fn touch_ups_of_a_mask_left_out_are_not_uploaded() {
    use super::scene;
    use crate::studio_model::{MaskRecord, Place, SharedMask, Stroke, StrokeMode};
    let (mut document, bands) = bare_document();
    // A mask of an input the bands do not have.
    let mut shared = SharedMask::new(vec!["sii".to_string()]);
    shared.touch_ups = vec![
        Stroke {
            points: vec![[4.0, 4.0], [20.0, 9.0]],
            radius: 3.0,
            hardness: 0.5,
            mode: StrokeMode::Add,
            opacity: None,
        },
        Stroke {
            points: vec![[8.0, 8.0]],
            radius: 3.0,
            hardness: 0.5,
            mode: StrokeMode::Subtract,
            opacity: None,
        },
    ];
    let mask = document.add_mask(shared);
    let layer = document.layers()[0].id;
    document.layer_mut(layer).unwrap().mask = Some(MaskRecord::Shared {
        mask,
        inverted: false,
    });
    let (drawn, _) = scene(
        &document,
        &bands,
        &Place::Final.view(),
        0,
        None,
        &mut Default::default(),
        &[],
    );
    assert!(drawn
        .omitted
        .iter()
        .any(|words| words.ends_with("(its mask)")));
    assert!(drawn.masks.is_empty(), "{} masks", drawn.masks.len());
}

/// With no stretch on top, Texture measures the picture beneath its
/// Tone step, which the samples leave out.
#[test]
fn texture_measures_the_picture_beneath_its_tone_step() {
    use super::scene;
    use crate::studio_model::Place;
    let (mut document, bands) = bare_document();
    document.add_picture_step(picture_step(
        crate::tone_step::OPERATION,
        crate::tone_step::new_settings(),
    ));
    let mut texture = crate::tone_step::new_settings();
    texture["texture"] = serde_json::json!(0.5);
    document.add_picture_step(picture_step(crate::tone_step::OPERATION, texture));
    assert!(super::needs_picture(&document));
    let (drawn, _) = scene(
        &document,
        &bands,
        &Place::Final.view(),
        0,
        None,
        &mut Default::default(),
        &[],
    );
    assert_eq!(drawn.finish.len(), 2);
    assert_eq!(drawn.combined(&[]).finish.len(), 1);
}

#[test]
fn a_heal_copies_from_inside_the_image() {
    use super::heal_offset_inside;
    use crate::studio_model::{Stroke, StrokeMode};
    let stroke = |x: f32, y: f32| Stroke {
        points: vec![[x, y]],
        radius: 5.0,
        hardness: 0.6,
        mode: StrokeMode::Add,
        opacity: None,
    };
    let size = (100, 60);
    // Room to the right: three radii there.
    assert_eq!(heal_offset_inside(&stroke(20.0, 30.0), None, size), [15, 0]);
    // At the right edge, to the left.
    assert_eq!(
        heal_offset_inside(&stroke(90.0, 30.0), None, size),
        [-15, 0]
    );
    // A source set outside the image is moved to its edge.
    assert_eq!(
        heal_offset_inside(&stroke(50.0, 30.0), Some([80, -40]), size),
        [45, -25]
    );
    // One inside is left as it is.
    assert_eq!(
        heal_offset_inside(&stroke(50.0, 30.0), Some([-20, 10]), size),
        [-20, 10]
    );
    // With no image yet, nothing is moved.
    assert_eq!(
        heal_offset_inside(&stroke(50.0, 30.0), Some([500, 0]), (0, 0)),
        [500, 0]
    );
}

#[test]
fn a_stars_layer_heals_its_stars_inside_its_group() {
    use super::{flow_document, scene, Bands};
    use crate::canvas::Mark;
    use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
    use crate::studio_model::{
        stars_layer, tool_step, Place, StepKind, StepRecord, Stroke, StrokeMode,
    };
    use seiza_compose::picture::FinishKind;
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = flow_document(&inputs);
    let removal = tool_step(serde_json::json!({ "provider": "sxt" }));
    let removal_id = removal.id;
    document.add_picture_step(removal);
    let stars = document.layers().last().unwrap().id;
    let heal = StepRecord::new(StepKind::Heal {
        matched: None,
        stroke: Stroke {
            points: vec![[10.0, 10.0]],
            radius: 4.0,
            hardness: 0.6,
            mode: StrokeMode::Add,
            opacity: None,
        },
        offset: [12, 0],
        shift: Vec::new(),
    });
    document.insert_layer_step(stars, heal).unwrap();
    assert_eq!(
        document.layers().last().unwrap().name,
        stars_layer(removal_id).name
    );
    let mut bands = Bands::default();
    bands.names = inputs.to_vec();
    bands.tile_band = vec![0, 1];
    bands.steps = vec![Vec::new(), Vec::new()];
    // The tool's result and its stars, as a run leaves them.
    let planes: Vec<std::sync::Arc<DerivedPlane>> = [false, true]
        .into_iter()
        .flat_map(|stars| (0..3).map(move |channel| (stars, channel)))
        .map(|(stars, channel)| {
            std::sync::Arc::new(DerivedPlane::of_samples(
                DerivedKey {
                    kind: DerivedKind::Tool {
                        step: removal_id,
                        channel,
                        stars,
                    },
                    bands: Vec::new(),
                    states: Vec::new(),
                    range: (0.0, 1.0),
                },
                16,
                16,
                vec![0.5; 256],
                1,
            ))
        })
        .collect();
    let bands = bands.with_derived(&planes);
    let (drawn, _) = scene(
        &document,
        &bands,
        &Place::Final.view(),
        0,
        None,
        &mut crate::output_stretch::ResolvedChains::default(),
        &[],
    );
    let marks: Vec<Mark> = drawn.layers.iter().map(|layer| layer.mark).collect();
    let heal_at = marks
        .iter()
        .position(|mark| matches!(mark, Mark::Step(index) if matches!(drawn.steps[*index], FinishKind::Heal { .. })))
        .unwrap_or_else(|| panic!("no heal among {marks:?}; left out {:?}", drawn.omitted));
    // Between the stars group's start and its end.
    assert!(matches!(
        marks[..heal_at]
            .iter()
            .rev()
            .find(|mark| !matches!(mark, Mark::Layer)),
        Some(Mark::GroupBegin)
    ));
    assert!(matches!(
        marks[heal_at + 1..]
            .iter()
            .find(|mark| !matches!(mark, Mark::Layer)),
        Some(Mark::GroupEnd)
    ));
}

#[test]
fn a_stretch_beneath_other_layers_is_resolved_from_what_is_beneath_it() {
    use super::{flow_document, new_stretch, scene, stretches_sampled_beneath, Bands};
    use crate::canvas::Mark;
    use crate::studio_model::{Place, StepKind, StepRecord};
    use seiza_compose::picture::FinishKind;
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = flow_document(&inputs);
    let adjustments: Vec<_> = document
        .layers()
        .iter()
        .filter(|layer| layer.source.is_adjustment())
        .map(|layer| layer.id)
        .collect();
    for id in adjustments {
        document.remove_layer(id);
    }
    let stretch = StepRecord::new(StepKind::Operation {
        operation: crate::studio_model::flow_operations::OUTPUT_STRETCH.to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({ "model": new_stretch("auto-mtf"), "color_strategy": "linked" }),
    });
    let stretch_id = stretch.id;
    document.add_picture_step(stretch);
    // On top, it is resolved from samples of the picture.
    assert!(stretches_sampled_beneath(&document).is_empty());
    // With a layer above it, from samples of what is beneath it.
    let top = document.layers()[0].clone();
    let mut above = top.clone();
    above.id = uuid::Uuid::new_v4();
    let count = document.layers().len();
    document.insert_layer(count, above).unwrap();
    assert!(stretches_sampled_beneath(&document).contains(&stretch_id));
    let mut bands = Bands::default();
    bands.names = inputs.to_vec();
    bands.tile_band = vec![0, 1];
    bands.steps = vec![Vec::new(), Vec::new()];
    let draw = |chains: &mut crate::output_stretch::ResolvedChains| {
        scene(
            &document,
            &bands,
            &Place::Final.view(),
            0,
            None,
            chains,
            &[],
        )
        .0
    };
    let waiting = draw(&mut Default::default());
    assert!(waiting
        .omitted
        .iter()
        .any(|words| words.ends_with(super::SAMPLING_BENEATH)));
    let mut chains = crate::output_stretch::ResolvedChains::default();
    let samples: Vec<f32> = (0..3000).map(|at| (at % 97) as f32 / 400.0).collect();
    chains
        .beneath
        .insert(stretch_id, (7, std::sync::Arc::new(samples)));
    let drawn = draw(&mut chains);
    assert!(
        drawn.layers.iter().any(|entry| matches!(
            entry.mark,
            Mark::Step(index) if matches!(drawn.steps[index], FinishKind::Stretch(_))
        )),
        "{:?}",
        drawn.omitted
    );
}

#[test]
fn groups_pass_through_clip_and_keep_painted_masks_behind_shared_ones() {
    use super::{flow_document, scene, Bands};
    use crate::canvas::Mark;
    use crate::studio_model::{MaskRecord, PaintedMask, Place, SharedMask, Stroke, StrokeMode};
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = flow_document(&inputs);
    let adjustments: Vec<_> = document
        .layers()
        .iter()
        .filter(|layer| layer.source.is_adjustment())
        .map(|layer| layer.id)
        .collect();
    for id in adjustments {
        document.remove_layer(id);
    }
    let ids: Vec<_> = document.layers().iter().map(|layer| layer.id).collect();
    let mut bands = Bands::default();
    bands.names = inputs.to_vec();
    bands.tile_band = vec![0, 1];
    bands.steps = vec![Vec::new(), Vec::new()];
    let draw = |document: &crate::studio_model::Document| {
        scene(
            document,
            &bands,
            &Place::Final.view(),
            0,
            None,
            &mut Default::default(),
            &[],
        )
        .0
    };
    let marks = |drawn: &super::Scene| -> Vec<Mark> {
        drawn.layers.iter().map(|layer| layer.mark).collect()
    };
    // The top layer in a group at half opacity.
    let group = document.group_layer(ids[1]).unwrap();
    document.layer_mut(group).unwrap().opacity = 0.5;
    let grouped = draw(&document);
    assert!(marks(&grouped).contains(&Mark::GroupBegin));
    // Passing through, the group is not drawn; its layer takes its
    // opacity.
    document.layer_mut(group).unwrap().pass_through = true;
    let passed = draw(&document);
    assert!(!marks(&passed).contains(&Mark::GroupBegin));
    let top = passed.layers.last().unwrap();
    assert!((top.opacity - 0.5 * document.layers()[1].opacity).abs() < 1e-6);
    // Clipped, the group shows within the mask of the layer beneath.
    document.layer_mut(group).unwrap().pass_through = false;
    let stroke = Stroke {
        points: vec![[5.0, 5.0]],
        radius: 3.0,
        hardness: 0.5,
        mode: StrokeMode::Add,
        opacity: None,
    };
    document.layer_mut(ids[0]).unwrap().mask = Some(MaskRecord::Painted(PaintedMask {
        strokes: vec![stroke.clone()],
        ..Default::default()
    }));
    document.layer_mut(group).unwrap().clipped = true;
    let clipped = draw(&document);
    let end = clipped
        .layers
        .iter()
        .find(|layer| layer.mark == Mark::GroupEnd)
        .unwrap();
    assert!(end.clip.is_some());
    // A painted mask stays when a shared mask is chosen, and limits the
    // layer as well.
    let shared = document.add_mask(SharedMask::new(vec!["ha".to_string()]));
    assert!(document.set_layer_shared_mask(ids[0], Some((shared, false))));
    let layer = &document.layers()[0];
    assert!(matches!(layer.mask, Some(MaskRecord::Shared { .. })));
    assert!(layer.painted_too.is_some());
    let behind = draw(&document);
    assert!(behind.layers.first().unwrap().mask.is_some());
    assert!(document.set_layer_shared_mask(ids[0], None));
    assert!(matches!(
        document.layers()[0].mask,
        Some(MaskRecord::Painted(_))
    ));
}

#[test]
fn a_pane_label_names_what_the_pane_draws() {
    use super::pane_caption;
    use crate::studio_model::Place;
    let stacked = Place::Input {
        channel: "oiii".into(),
        after: None,
    };
    let tools = Place::Input {
        channel: "oiii".into(),
        after: Some(uuid::Uuid::new_v4()),
    };
    // The scene for the tools step is still being built: the label
    // names the stacked view on screen, and the tools step as next.
    assert_eq!(
        pane_caption(&tools, Some(stacked.clone())),
        (stacked.clone(), Some(tools.clone()))
    );
    assert_eq!(
        pane_caption(&tools, Some(tools.clone())),
        (tools.clone(), None)
    );
    assert_eq!(pane_caption(&tools, None), (tools, None));
}

#[test]
fn a_pane_label_lists_tools_to_run_apart_from_what_is_not_drawn() {
    let omitted = vec![
        format!("Noise reduction{}", super::NOT_RUN),
        "edited file (reading)".to_string(),
        format!("Sharpening on Ha{}", super::NOT_RUN),
    ];
    assert_eq!(
        super::left_out_lines(&omitted, 2),
        [
            "To run: Noise reduction, Sharpening on Ha",
            "Not drawn: edited file (reading)",
            "2 parts only in exports",
        ]
    );
    assert_eq!(super::left_out_lines(&[], 1), ["1 part only in exports"]);
    assert!(super::left_out_lines(&[], 0).is_empty());
}

#[test]
fn stars_with_a_stretch_of_their_own_are_drawn_with_it() {
    use super::{flow_document, new_stretch, scene, Bands};
    use crate::studio_model::{LayerSource, Place, StageKind, StepRecord};
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = flow_document(&inputs);
    // The stars a tool took out of Ha, on a layer of their own.
    let mut stars = document
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, LayerSource::Band { band } if band == "ha"))
        .cloned()
        .expect("Ha's layer");
    stars.id = uuid::Uuid::new_v4();
    stars.name = "Ha stars".to_string();
    stars.source = LayerSource::Band {
        band: "ha@stars".to_string(),
    };
    document.insert_layer(0, stars).expect("a layer");
    let mut bands = Bands::default();
    bands.names = vec!["ha".to_string(), "oiii".to_string(), "ha@stars".to_string()];
    bands.tile_band = vec![0, 1, 2];
    bands.steps = vec![Vec::new(), Vec::new(), Vec::new()];
    let stretches = |document: &crate::studio_model::Document| {
        let (drawn, _) = scene(
            document,
            &bands,
            &Place::Final.view(),
            0,
            None,
            &mut crate::output_stretch::ResolvedChains::default(),
            &[],
        );
        format!("{:?}", drawn.layer_stretches)
    };
    let following = stretches(&document);
    assert!(!following.contains("Asinh"), "{following}");
    // A Stretch step of the stars alone, a copy of Ha's set to another
    // kind, as "Stretch on their own" adds.
    let at = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .rposition(|step| step.band.as_deref() == Some("ha"))
        .expect("Ha's stretch");
    let like = &document.stage(StageKind::Stretch).steps[at];
    let mut settings = match &like.kind {
        crate::studio_model::StepKind::Operation { settings, .. } => settings.clone(),
        _ => serde_json::json!({}),
    };
    if !settings.is_object() {
        settings = serde_json::json!({ "color_strategy": "linked" });
    }
    settings["model"] = new_stretch("asinh");
    let mut own = StepRecord::new(like.kind.clone());
    own.band = Some("ha@stars".to_string());
    let id = own.id;
    document
        .insert_step(StageKind::Stretch, at + 1, own)
        .expect("a step");
    document.set_step_settings(id, settings);
    let own = stretches(&document);
    assert!(own.contains("Asinh"), "{own}");
}

#[test]
fn a_layers_own_tool_with_an_opacity_is_mixed_with_the_layer_before_it() {
    use super::{flow_document, scene, Bands};
    use crate::canvas::Mark;
    use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
    use crate::studio_model::{LayerSource, Place, StepKind, StepRecord};
    use seiza_compose::picture::Blend;
    let inputs = ["ha".to_string(), "oiii".to_string()];
    let mut document = flow_document(&inputs);
    let layer = document
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, LayerSource::Band { band } if band == "ha"))
        .map(|layer| layer.id)
        .expect("Ha's layer");
    let tool = StepRecord::new(StepKind::Operation {
        operation: crate::studio_model::flow_operations::NOISE_REDUCTION.to_string(),
        accepts: crate::image_steps::Accepts::Display,
        settings: serde_json::json!({ "provider": "nxt", "parameters": {} }),
    });
    let tool_id = tool.id;
    document.insert_layer_step(layer, tool).expect("a step");
    let mut bands = Bands::default();
    bands.names = inputs.to_vec();
    bands.tile_band = vec![0, 1];
    bands.steps = vec![Vec::new(), Vec::new()];
    let result = std::sync::Arc::new(DerivedPlane::of_samples(
        DerivedKey {
            kind: DerivedKind::Tool {
                step: tool_id,
                channel: 0,
                stars: false,
            },
            bands: Vec::new(),
            states: Vec::new(),
            range: (0.0, 1.0),
        },
        16,
        16,
        vec![0.5; 256],
        1,
    ));
    let bands = bands.with_derived(&[result]);
    let draw = |document: &crate::studio_model::Document| {
        scene(
            document,
            &bands,
            &Place::Final.view(),
            0,
            None,
            &mut crate::output_stretch::ResolvedChains::default(),
            &[],
        )
        .0
    };
    // In full, the tool's result is the layer.
    let full = draw(&document);
    let groups = |drawn: &super::Scene| {
        drawn
            .layers
            .iter()
            .filter(|layer| layer.mark == Mark::GroupBegin)
            .count()
    };
    let before = groups(&full);
    // At 40%, the result is over the layer as it was, in a group that
    // has the layer's opacity and blend.
    assert!(document.set_step_opacity(tool_id, 0.4));
    let mixed = draw(&document);
    assert_eq!(mixed.omitted, full.omitted);
    assert_eq!(groups(&mixed), before + 1);
    assert_eq!(mixed.layers.len(), full.layers.len() + 3);
    let over = mixed
        .layers
        .iter()
        .position(|layer| layer.mark == Mark::Layer && (layer.opacity - 0.4).abs() < 1e-6)
        .expect("the tool's result at its opacity");
    assert_eq!(mixed.layers[over].blend, Blend::Normal);
    assert_eq!(mixed.layers[over + 1].mark, Mark::GroupEnd);
    assert_eq!(mixed.layers[over - 1].mark, Mark::Layer);
    assert_eq!(mixed.layers[over - 2].mark, Mark::GroupBegin);
    // One stretch row more: the layer before the tool has its own.
    assert_eq!(mixed.layer_bands.len(), full.layer_bands.len() + 1);
    // A heal of the layer after the tool heals both members of the
    // group, the layer before the tool and the tool's result.
    let heal = StepRecord::new(StepKind::Heal {
        matched: None,
        stroke: crate::studio_model::Stroke {
            points: vec![[10.0, 10.0]],
            radius: 4.0,
            hardness: 0.6,
            mode: crate::studio_model::StrokeMode::Add,
            opacity: None,
        },
        offset: [12, 0],
        shift: Vec::new(),
    });
    let heal_id = heal.id;
    document.insert_layer_step(layer, heal).expect("a step");
    let healed = draw(&document);
    assert_eq!(healed.omitted, full.omitted);
    let mut healed_layers: Vec<usize> = healed.heals.iter().map(|heal| heal.layer).collect();
    healed_layers.sort_unstable();
    assert_eq!(healed_layers, [over - 1, over]);
    assert!(healed.heals.iter().all(|heal| heal.matched.is_none()));
    // What the heal adds along its stroke reaches the compositor, with
    // its new source.
    let surface = crate::studio_model::HealSurface::from(&seiza_compose::heal::HealMatch::level([
        0.25, 0.0, 0.0,
    ]));
    assert!(document.set_heal(heal_id, [-9, 3], Some(surface)));
    let matched = draw(&document);
    assert_eq!(matched.heals.len(), 2);
    for heal in &matched.heals {
        assert_eq!(heal.offset, [-9, 3]);
        assert!((heal.added(10, 10) - 0.25).abs() < 1e-6);
    }
    assert!(!document.set_heal(tool_id, [0, 0], None));
}

#[test]
fn a_stroke_s_strength_decides_how_its_segments_change_the_mask() {
    use super::segments;
    use crate::studio_model::{Stroke, StrokeMode};
    use seiza_compose::picture::SegmentBlend;
    let stroke = |mode, opacity| Stroke {
        points: vec![[10.0, 10.0], [30.0, 10.0], [50.0, 20.0]],
        radius: 6.0,
        hardness: 0.5,
        mode,
        opacity,
    };
    // A stroke made before strokes had a strength, and a heal's: all
    // the way, its soft edge adding to what is beneath.
    let old = segments(&stroke(StrokeMode::Add, None));
    assert_eq!(old.len(), 2);
    assert!(old
        .iter()
        .all(|s| s.value == 1.0 && s.blend == SegmentBlend::Toward));
    let erased = segments(&stroke(StrokeMode::Subtract, None));
    assert!(erased
        .iter()
        .all(|s| s.value == 0.0 && s.blend == SegmentBlend::Toward));
    // Painted at 40%: raised to 0.4 once along the stroke.
    let painted = segments(&stroke(StrokeMode::Add, Some(0.4)));
    assert!(painted
        .iter()
        .all(|s| s.value == 0.4 && s.blend == SegmentBlend::Raise));
    // Erased at 40%: lowered to 0.6 at most.
    let lowered = segments(&stroke(StrokeMode::Subtract, Some(0.4)));
    assert!(lowered
        .iter()
        .all(|s| (s.value - 0.6).abs() < 1e-6 && s.blend == SegmentBlend::Lower));
}

#[test]
fn a_view_of_the_stars_alone_applies_the_star_stretch_once_it_reaches_it() {
    use super::{flow_document, reaches_star_stretch};
    use crate::studio_model::{
        flow_operations, input_steps, StageKind, StepKind, StepRecord, UpTo,
    };
    let mut document = flow_document(&["red".to_string(), "red@stars".to_string()]);
    let mut star_stretch = StepRecord::new(StepKind::Operation {
        operation: flow_operations::STAR_STRETCH.to_string(),
        accepts: crate::image_steps::Accepts::Either,
        settings: crate::studio_model::starting_settings(flow_operations::STAR_STRETCH),
    });
    star_stretch.band = Some("red@stars".to_string());
    let id = star_stretch.id;
    document
        .insert_step(StageKind::Stretch, usize::MAX, star_stretch)
        .expect("a step");
    let steps = input_steps(&document, "red@stars");
    let at = steps.iter().position(|step| step.id == id).expect("listed");
    assert!(at > 0, "a step before the star stretch");
    // Up to the step before it, the stars keep their input's stretch.
    assert!(!reaches_star_stretch(
        &document,
        UpTo::Step(steps[at - 1].id),
        "red@stars"
    ));
    assert!(reaches_star_stretch(&document, UpTo::Step(id), "red@stars"));
    assert!(reaches_star_stretch(&document, UpTo::Final, "red@stars"));
    assert!(reaches_star_stretch(
        &document,
        UpTo::EndOf(StageKind::Stretch),
        "red@stars"
    ));
    assert!(!reaches_star_stretch(
        &document,
        UpTo::StartOf(StageKind::Stretch),
        "red@stars"
    ));
}

#[test]
fn a_new_deconvolution_has_every_setting_within_its_slider() {
    let settings = super::new_deconvolution();
    for (key, _, low, high) in super::DECONVOLUTION_SETTINGS {
        let value = settings[key].as_f64().expect(key);
        assert!((low..=high).contains(&value), "{key} {value}");
    }
    assert!(settings["iterations"].is_u64());
    // A step that leaves settings out shows the values a slider's
    // first move writes, which are the ones the step then runs with.
    let partial = serde_json::json!({ "amount": 0.6 });
    let filled = crate::studio_model::filled_settings(
        crate::studio_model::flow_operations::DECONVOLUTION,
        &partial,
    );
    for (key, _, low, _) in super::DECONVOLUTION_SETTINGS {
        assert_eq!(
            Some(super::deconvolution_value(&partial, key, low)),
            filled[key].as_f64(),
            "{key}"
        );
    }
    assert_eq!(super::deconvolution_value(&partial, "amount", 0.0), 0.6);
}

/// A new Stretch step is Layered, HDR, with a value written for every
/// setting its sliders show. A stretch added to an input that has one
/// is a generalized hyperbolic stretch, which the canvas draws from
/// what the first stretch left; so is a new Output stretch.
#[test]
fn a_new_stretch_step_is_layered_hdr_with_every_setting_written() {
    use super::{flow_document, new_stretch};
    use crate::studio_model::{flow_operations, StageKind, StepKind};
    let settings_of = |step: &super::StepRecord| match &step.kind {
        StepKind::Operation { settings, .. } => settings.clone(),
        _ => panic!("a stretch is an operation"),
    };
    // A new picture's inputs each start with the stretch.
    let mut document = flow_document(&["ha".to_string(), "oiii".to_string()]);
    let stretches: Vec<_> = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .filter(|step| step.kind.name() == flow_operations::STRETCH)
        .map(settings_of)
        .collect();
    assert!(stretches.len() >= 2, "{}", stretches.len());
    for settings in &stretches {
        assert_eq!(settings["model"], new_stretch("layered-hdr"));
    }
    // The first stretch of an input with none.
    let first = settings_of(&super::stretch_step(&document, Some("file")));
    let model = &first["model"];
    assert_eq!(model["type"], "layered-hdr");
    assert_eq!(first["color_strategy"], "linked");
    let label = |kind: &str| {
        super::STRETCHES
            .iter()
            .find(|(name, _)| *name == kind)
            .map(|(_, label)| *label)
    };
    assert_eq!(label("layered-hdr"), Some("Layered, HDR"));
    let sliders = super::stretch_settings("layered-hdr");
    assert_eq!(sliders.len(), 8);
    for (key, label, low, high) in sliders {
        let value = model[*key].as_f64().unwrap_or(f64::NAN);
        assert!((*low..=*high).contains(&value), "{label}: {value}");
    }
    assert_eq!(model["target_background"], 0.15);
    assert_eq!(model["aggressiveness"], 0.5);
    assert_eq!(model["knee"], 0.75);
    assert_eq!(model["core_compression"], 0.7);
    assert_eq!(model["core_threshold"], 100.0);
    assert_eq!(model["core_scale"], 12.0);
    // A stretch after another of the same input, and an output stretch.
    let later = super::stretch_step(&document, Some("ha"));
    assert_eq!(later.band.as_deref(), Some("ha"));
    assert_eq!(settings_of(&later)["model"], new_stretch("ghs"));
    document
        .insert_step(StageKind::Stretch, usize::MAX, later)
        .expect("a step");
    assert_eq!(
        settings_of(&super::output_stretch_step())["model"],
        new_stretch("ghs")
    );
}

/// The amount a slider shows for a step that stores none is the amount
/// the canvas draws the step with, and a new step is written with it.
#[test]
fn a_slider_shows_the_amount_a_step_is_drawn_with() {
    use crate::studio_model::{flow_operations, starting_settings, step_amount};
    for name in [
        "Exposure",
        "Curves",
        "Saturation",
        super::GREEN_REDUCTION,
        flow_operations::STAR_STRETCH,
    ] {
        let (low, high) = super::amount_range(name).expect(name);
        for stored in [serde_json::Value::Null, serde_json::json!({})] {
            let shown = super::amount_in(name, &stored);
            assert_eq!(
                Some(shown),
                step_amount(name, &stored).map(|amount| amount as f32),
                "{name}"
            );
            assert_eq!(shown, super::amount_in(name, &starting_settings(name)));
            assert!((low..=high).contains(&shown), "{name} {shown}");
        }
        let set = serde_json::json!({ "amount": 0.25 });
        assert_eq!(super::amount_in(name, &set), 0.25);
    }
    // A Background extraction's amount is its strength, in full unless
    // the step says otherwise.
    let background = starting_settings(flow_operations::BACKGROUND);
    assert_eq!(
        super::amount_in(flow_operations::BACKGROUND, &background),
        1.0
    );
    let mut bare = background.clone();
    bare.as_object_mut().unwrap().remove("strength");
    assert_eq!(super::amount_in(flow_operations::BACKGROUND, &bare), 1.0);
    // A step with no amount has none to show.
    assert_eq!(super::amount_in(crate::tone_step::OPERATION, &bare), 0.0);
}

#[test]
fn a_heal_of_a_layer_is_as_strong_as_its_opacity() {
    use super::{heal_strokes, step_strokes};
    use crate::studio_model::{StepKind, StepRecord, Stroke, StrokeMode};
    let mut heal = StepRecord::new(StepKind::Heal {
        matched: None,
        stroke: Stroke {
            points: vec![[10.0, 10.0], [20.0, 12.0]],
            radius: 4.0,
            hardness: 0.6,
            mode: StrokeMode::Add,
            opacity: None,
        },
        offset: [12, 0],
        shift: Vec::new(),
    });
    // In full, the stroke covers as it is painted.
    assert!(heal_strokes(&heal)
        .iter()
        .all(|stroke| stroke.value() == 1.0));
    heal.opacity = 0.25;
    let strokes = heal_strokes(&heal);
    assert_eq!(strokes.len(), step_strokes(&heal).len());
    assert!(strokes.iter().all(|stroke| stroke.value() == 0.25));
}

/// A document with one band layer and a file layer on top, the bands
/// with the file's three planes when `read`, and the file layer's id.
fn with_file_layer(read: bool) -> (crate::studio_model::Document, super::Bands, uuid::Uuid) {
    use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
    use crate::studio_model::{FileStamp, LayerFile};
    let (mut document, bands) = bare_document();
    let layer = document.add_file_layer(
        "Retouched",
        LayerFile {
            name: "Iris.edit.tif".to_string(),
            stamp: FileStamp {
                bytes: 1,
                modified_nanos: 1,
                sha256: "ab".repeat(32),
            },
            follows: None,
            origin: None,
        },
    );
    if !read {
        return (document, bands, layer);
    }
    let planes: Vec<std::sync::Arc<DerivedPlane>> = (0..3)
        .map(|channel| {
            std::sync::Arc::new(DerivedPlane::of_samples(
                DerivedKey {
                    kind: DerivedKind::File { layer, channel },
                    bands: Vec::new(),
                    states: Vec::new(),
                    range: (0.0, 1.0),
                },
                16,
                16,
                vec![0.5; 256],
                1,
            ))
        })
        .collect();
    (document, bands.with_derived(&planes), layer)
}

fn final_scene(document: &crate::studio_model::Document, bands: &super::Bands) -> super::Scene {
    super::scene(
        document,
        bands,
        &crate::studio_model::Place::Final.view(),
        0,
        None,
        &mut crate::output_stretch::ResolvedChains::default(),
        &[],
    )
    .0
}

#[test]
fn a_file_layer_is_drawn_as_a_group_of_its_channels_over_the_layers_beneath() {
    use crate::canvas::Mark;
    use crate::studio_model::{BlendMode, Stroke, StrokeMode};
    use seiza_compose::picture::Blend;
    let (mut document, bands, layer) = with_file_layer(true);
    let before = final_scene(&document, &bands).layers.len();
    document.remove_layer(layer);
    let beneath = final_scene(&document, &bands).layers.len();
    // A group of red, green and blue, each in its primary, over what
    // is beneath: begin, three channels, end.
    assert_eq!(before, beneath + 5);
    let (mut document, bands, layer) = with_file_layer(true);
    let drawn = final_scene(&document, &bands);
    let group = &drawn.layers[beneath..];
    assert_eq!(group[0].mark, Mark::GroupBegin);
    assert_eq!(group[4].mark, Mark::GroupEnd);
    let colors: Vec<[f32; 3]> = group[1..4].iter().map(|channel| channel.color).collect();
    assert_eq!(colors, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    assert!(group[1..4].iter().all(|channel| channel.working));
    let blends: Vec<Blend> = group[1..4].iter().map(|channel| channel.blend).collect();
    assert_eq!(blends, [Blend::Normal, Blend::Add, Blend::Add]);
    assert_eq!((group[4].opacity, group[4].blend), (1.0, Blend::Normal));
    assert_eq!(group[4].mask, None);
    assert!(
        drawn
            .omitted
            .iter()
            .all(|left| !left.starts_with("Retouched")),
        "{:?}",
        drawn.omitted
    );
    // The layer's opacity, blend and painted mask are the group's.
    {
        let record = document.layer_mut(layer).unwrap();
        record.opacity = 0.4;
        record.blend = BlendMode::Screen;
    }
    document
        .paint_layer_mask(
            layer,
            Stroke {
                points: vec![[4.0, 4.0], [9.0, 6.0]],
                radius: 3.0,
                hardness: 0.5,
                mode: StrokeMode::Add,
                opacity: None,
            },
        )
        .unwrap();
    let drawn = final_scene(&document, &bands);
    let end = drawn.layers.last().unwrap();
    assert_eq!((end.opacity, end.blend), (0.4, Blend::Screen));
    assert!(end.mask.is_some());
    // Hidden, it is not drawn at all.
    document.layer_mut(layer).unwrap().visible = false;
    assert_eq!(final_scene(&document, &bands).layers.len(), beneath);
}

#[test]
fn a_file_layer_whose_file_is_not_read_is_left_out_by_name() {
    let (document, bands, layer) = with_file_layer(false);
    let drawn = final_scene(&document, &bands);
    let file = "Retouched (Iris.edit.tif)".to_string();
    assert!(drawn.omitted.contains(&file), "{:?}", drawn.omitted);
    // The layers beneath are drawn as they are without it.
    let mut without = document.clone();
    without.remove_layer(layer);
    assert_eq!(
        drawn.layers.len(),
        final_scene(&without, &bands).layers.len()
    );
    // One input alone is its own picture: the file layer is not in it.
    let channel = super::scene(
        &document,
        &bands,
        &crate::studio_model::Place::Input {
            channel: "ha".to_string(),
            after: None,
        }
        .view(),
        0,
        None,
        &mut crate::output_stretch::ResolvedChains::default(),
        &[],
    )
    .0;
    assert!(!channel.omitted.contains(&file), "{:?}", channel.omitted);
    assert_eq!(channel.layers.len(), 1);
}
