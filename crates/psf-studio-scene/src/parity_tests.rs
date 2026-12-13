//! Tests that hold PSF Studio's export and PSF Guard's server to the same
//! pixels: every operation a render draws changes the picture, and one
//! document with every kind of step, layer and mask renders to pinned
//! bytes.

use crate::image_steps::Accepts;
use crate::render::Rendered;
use crate::render_tests::{bare, bytes, document, picture_step, render, sky, write_store};
use crate::rendered::{rendered, Drawing};
use crate::studio_model::InputName;
use crate::studio_model::{
    adjustment_layer, flow_operations as op, starting_settings, step_operations as own, BlendMode,
    CropRecord, Document, HealSurface, LayerSource, MaskRecord, MaskShape, Place, SharedMask,
    StageKind, StepKind, StepRecord, Stroke, StrokeMode,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// A small frame: each render of it takes a moment.
const SMALL: (usize, usize) = (320, 240);

/// Which store a document for one operation is rendered from.
#[derive(Clone, Copy, PartialEq)]
enum Inputs {
    /// H-alpha and OIII.
    Narrowband,
    /// Red, green and blue, and the stars a tool took out of each.
    ColorWithStars,
    /// Red, green and blue, with green the brightest.
    GreenSky,
}

const NARROWBAND: [&str; 2] = ["ha", "oiii"];
const COLOR: [&str; 3] = ["red", "green", "blue"];
const COLOR_WITH_STARS: [&str; 6] = [
    "red",
    "green",
    "blue",
    "red@stars",
    "green@stars",
    "blue@stars",
];

fn store(folder: &Path, inputs: Inputs) -> PathBuf {
    let (width, height) = SMALL;
    match inputs {
        Inputs::Narrowband => write_store(folder, width, height, &NARROWBAND, &sky(width, height)),
        Inputs::ColorWithStars => write_store(
            folder,
            width,
            height,
            &COLOR_WITH_STARS,
            &crate::render_tests::starless_and_stars(width, height, 3),
        ),
        Inputs::GreenSky => {
            let pixel = sky(width, height);
            // The sky is dimmer in each later channel: green takes the
            // first channel's, the brightest.
            write_store(folder, width, height, &COLOR, &|channel, x, y| {
                pixel([1, 0, 2][channel], x, y)
            })
        }
    }
}

/// The settings a step of `operation` starts with, with `changes` over
/// them.
fn settings_with(operation: &str, changes: serde_json::Value) -> serde_json::Value {
    let mut settings = starting_settings(operation);
    if !settings.is_object() {
        settings = json!({});
    }
    for (key, value) in changes.as_object().expect("an object of changes") {
        settings[key] = value.clone();
    }
    settings
}

/// A document with one step of `operation` at settings other than the
/// ones it starts with, the step's id, and the store it is rendered from.
/// The inputs are stretched, so the picture is not black.
fn document_with(operation: &str) -> (Document, Uuid, Inputs) {
    let mut document = bare(document(&NARROWBAND));
    crate::render_tests::stretch_inputs_with(&mut document, "asinh");
    let on_picture = |document: &mut Document, changes: serde_json::Value| {
        let step = picture_step(operation, settings_with(operation, changes));
        let id = step.id;
        document.add_picture_step(step);
        id
    };
    let step = match operation {
        own::TONE => on_picture(&mut document, json!({ "exposure": 0.8, "contrast": 0.4 })),
        own::TONE_CURVE => on_picture(&mut document, json!({ "lights": 0.6, "shadows": -0.4 })),
        own::COLOR_MIXER => on_picture(
            &mut document,
            json!({
                "red_saturation": -0.8, "orange_saturation": -0.8, "aqua_saturation": -0.8,
                "blue_saturation": -0.8, "green_saturation": -0.8, "red_luminance": 0.4,
            }),
        ),
        own::COLOR_GRADING => on_picture(
            &mut document,
            json!({ "global_luminance": 0.3, "shadows_hue": 200.0, "shadows_saturation": 0.6 }),
        ),
        own::MULTISCALE_HDR => on_picture(&mut document, json!({ "amount": 0.9, "scale": 16.0 })),
        own::HDR_TO_SDR => {
            document.headroom = Some(2.0);
            on_picture(&mut document, json!({ "starts_at": 0.5, "detail": 0.5 }))
        }
        own::WHITE_BALANCE => {
            on_picture(&mut document, json!({ "temperature": 0.6, "tint": -0.4 }))
        }
        own::UNSHARP_MASK => on_picture(&mut document, json!({ "amount": 2.0, "radius": 2.0 })),
        own::GLOW => on_picture(
            &mut document,
            json!({ "amount": 0.8, "radius": 3.0, "black_point": 0.1 }),
        ),
        own::COLOR_NOISE => on_picture(
            &mut document,
            json!({ "amount": 1.0, "radius": 2.0, "protect_above": 1.0 }),
        ),
        own::LOCAL_EQUALIZATION => on_picture(
            &mut document,
            json!({ "amount": 0.8, "limit": 3.0, "radius": 12.0 }),
        ),
        // Under a level the test picture reaches, so the step changes it.
        own::COMPRESS_HIGHLIGHTS => {
            on_picture(&mut document, json!({ "ceiling": 0.6, "knee": 0.3 }))
        }
        // The picture beneath and an input by name.
        own::PIXEL_MATH => on_picture(
            &mut document,
            json!({ "mode": "split", "red": "g", "green": "mean(r, OIII)", "blue": "~b * Ha" }),
        ),
        own::EXPOSURE => on_picture(&mut document, json!({ "amount": 1.0 })),
        own::CURVES => on_picture(&mut document, json!({ "amount": 0.9 })),
        own::SATURATION => on_picture(&mut document, json!({ "amount": 2.0 })),
        own::BLACK_POINT => on_picture(&mut document, json!({ "amount": 0.3 })),
        op::GREEN_REDUCTION => {
            document = bare(crate::render_tests::document(&COLOR));
            crate::render_tests::stretch_inputs_with(&mut document, "asinh");
            let step = on_picture(&mut document, json!({ "amount": 1.0 }));
            return (document, step, Inputs::GreenSky);
        }
        op::OUTPUT_STRETCH => on_picture(
            &mut document,
            json!({ "model": {
                "type": "ghs", "stretch_factor": 3.0, "local_intensity": 4.0,
                "symmetry_point": 0.2, "protect_shadows": 0.0, "protect_highlights": 1.0,
                "black": 0.0, "white": 1.0,
            }}),
        ),
        op::STRETCH => document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::STRETCH)
            .map(|step| step.id)
            .expect("an input's stretch"),
        op::NARROWBAND => {
            let step = document
                .stage(StageKind::Stretch)
                .steps
                .iter()
                .find(|step| step.kind.name() == op::NARROWBAND)
                .map(|step| step.id);
            let step = step.unwrap_or_else(|| {
                let step = crate::scene::operation(op::NARROWBAND, Accepts::Either);
                let id = step.id;
                document.insert_step(StageKind::Stretch, 0, step).unwrap();
                id
            });
            let mut balance = crate::studio_model::starting_balance();
            balance["oiii_boost"] = json!(2.0);
            document.set_step_settings(step, json!({ "balance": balance }));
            step
        }
        op::STAR_STRETCH => {
            document = bare(crate::render_tests::document(&COLOR_WITH_STARS));
            let end = document.stage(StageKind::Stretch).steps.len();
            let mut step = crate::render_tests::rgb_star_stretch();
            let id = step.id;
            if let StepKind::Operation { settings, .. } = &mut step.kind {
                settings["amount"] = json!(7.0);
            }
            document.insert_step(StageKind::Stretch, end, step).unwrap();
            return (document, id, Inputs::ColorWithStars);
        }
        other => {
            panic!("{other} is marked Drawn in RENDERED: add a document with one such step here")
        }
    };
    (document, step, Inputs::Narrowband)
}

fn clean(rendered: &Rendered, what: &str) {
    assert!(
        rendered.not_drawn.is_empty(),
        "{what}: {:?}",
        rendered.not_drawn
    );
}

/// A White balance step with Temperature above 0 raises red against blue
/// in the rendered picture, and one with Tint below 0 raises green against
/// red and blue.
#[test]
fn white_balance_moves_the_channels_the_way_its_controls_say() {
    let folder = tempfile::tempdir().unwrap();
    let store = store(folder.path(), Inputs::Narrowband);
    let rendered = |settings: serde_json::Value| {
        let mut document = bare(document(&NARROWBAND));
        crate::render_tests::stretch_inputs_with(&mut document, "asinh");
        document.add_picture_step(picture_step(
            own::WHITE_BALANCE,
            settings_with(own::WHITE_BALANCE, settings),
        ));
        let picture = render(&document, &store, &Place::Final);
        clean(&picture, own::WHITE_BALANCE);
        crate::render_tests::at(&picture, 190, 140)
    };
    let neutral = rendered(json!({}));
    let warm = rendered(json!({ "temperature": 0.6 }));
    let green = rendered(json!({ "tint": -0.6 }));
    assert!(neutral.iter().all(|value| *value > 0.01), "{neutral:?}");
    assert!(warm[0] > neutral[0] && warm[2] < neutral[2], "{warm:?}");
    assert!(
        green[1] / green[0] > neutral[1] / neutral[0]
            && green[1] / green[2] > neutral[1] / neutral[2],
        "{green:?}"
    );
}

/// A step behind a linear gradient changes the picture past the
/// gradient's end, leaves it alone before the gradient's start, and
/// changes it in part between them. A radial gradient limits the step to
/// its ellipse.
#[test]
fn a_gradient_mask_limits_a_step_of_the_picture() {
    use crate::studio_model::MaskGradient;
    let folder = tempfile::tempdir().unwrap();
    let store = store(folder.path(), Inputs::Narrowband);
    let mut document = bare(document(&NARROWBAND));
    crate::render_tests::stretch_inputs_with(&mut document, "asinh");
    let off = render(&document, &store, &Place::Final);
    let layer = document.add_picture_step(picture_step(
        own::EXPOSURE,
        settings_with(own::EXPOSURE, json!({ "amount": 1.0 })),
    ));
    let everywhere = render(&document, &store, &Place::Final);
    document
        .add_mask_gradient(layer, MaskGradient::linear([80.0, 0.0], [240.0, 0.0]))
        .unwrap();
    let linear = render(&document, &store, &Place::Final);
    assert_eq!((linear.image.width, linear.image.height), (320, 240));
    clean(&linear, "a linear gradient");
    let at = |picture: &Rendered, x: usize| crate::render_tests::at(picture, x, 120)[0];
    assert!(at(&everywhere, 160) > at(&off, 160) + 0.01);
    assert_eq!(at(&linear, 20), at(&off, 20));
    assert_eq!(at(&linear, 300), at(&everywhere, 300));
    assert!(at(&linear, 110) > at(&off, 110) && at(&linear, 110) < at(&everywhere, 110));

    document
        .set_mask_gradient(layer, 0, MaskGradient::radial([160.0, 120.0], [60.0, 40.0]))
        .unwrap();
    let radial = render(&document, &store, &Place::Final);
    clean(&radial, "a radial gradient");
    assert_eq!(at(&radial, 160), at(&everywhere, 160));
    assert_eq!(at(&radial, 20), at(&off, 20));
    assert_eq!(at(&radial, 300), at(&off, 300));
}

/// Each operation a render draws changes the picture: with the step on,
/// the bytes differ from the same document with the step off, and nothing
/// is listed as not drawn. An operation marked Drawn that no code draws
/// fails here.
#[test]
fn each_drawn_operation_changes_the_picture() {
    let folder = tempfile::tempdir().unwrap();
    let stores = [Inputs::Narrowband, Inputs::ColorWithStars, Inputs::GreenSky].map(|inputs| {
        let folder = folder.path().join(match inputs {
            Inputs::Narrowband => "narrowband",
            Inputs::ColorWithStars => "color",
            Inputs::GreenSky => "green",
        });
        std::fs::create_dir_all(&folder).unwrap();
        (inputs, store(&folder, inputs))
    });
    for (operation, drawing) in rendered() {
        if drawing != Drawing::Drawn {
            continue;
        }
        let (mut document, step, inputs) = document_with(operation);
        let store = &stores.iter().find(|(known, _)| *known == inputs).unwrap().1;
        let on = render(&document, store, &Place::Final);
        clean(&on, operation);
        assert!(document.set_step_enabled(step, false), "{operation}");
        let off = render(&document, store, &Place::Final);
        clean(&off, operation);
        assert!(
            bytes(&on) != bytes(&off),
            "{operation} changed no pixel of the picture"
        );
    }
}

/// A step that draws nothing leaves the picture as it is, and a step of
/// an operation this build does not know is listed as not drawn.
#[test]
fn a_step_that_draws_nothing_is_silent_only_when_it_is_known() {
    let folder = tempfile::tempdir().unwrap();
    let store = store(folder.path(), Inputs::Narrowband);
    let mut plain = bare(document(&NARROWBAND));
    crate::render_tests::stretch_inputs_with(&mut plain, "asinh");
    let without = render(&plain, &store, &Place::Final);
    clean(&without, "the plain picture");
    let unknown = StepRecord::new(StepKind::Operation {
        operation: "An operation of a later version".to_string(),
        accepts: Accepts::Display,
        settings: json!({ "amount": 1.0 }),
    });
    let mut document = plain.clone();
    let id = unknown.id;
    document.add_picture_step(unknown);
    let rendered = render(&document, &store, &Place::Final);
    assert_eq!(
        rendered.not_drawn,
        ["An operation of a later version (this version does not know the step)"]
    );
    // Off, it is not part of the picture, and nothing is listed.
    document.set_step_enabled(id, false);
    clean(&render(&document, &store, &Place::Final), "the step off");
    // A layered stretch of the combined picture is drawn nowhere: the
    // picture is as without it, and says so.
    for kind in ["layered", "layered-hdr"] {
        let mut document = plain.clone();
        document.add_picture_step(picture_step(
            op::OUTPUT_STRETCH,
            json!({ "color_strategy": "linked", "model": crate::scene::new_stretch(kind) }),
        ));
        let rendered = render(&document, &store, &Place::Final);
        assert_eq!(
            rendered.not_drawn,
            [crate::scene::LAYERED_OUTPUT_STRETCH],
            "{kind}"
        );
        assert!(bytes(&rendered) == bytes(&without), "{kind}");
    }
}

/// The frame of [`everything`].
const FRAME: (usize, usize) = (480, 360);

/// The inputs of [`everything`]: red, green and blue, the stars a tool
/// took out of each, and two narrowband lines.
const EVERY_INPUT: [&str; 8] = [
    "red",
    "green",
    "blue",
    "red@stars",
    "green@stars",
    "blue@stars",
    "ha",
    "oiii",
];

fn stroke(
    points: &[[f32; 2]],
    radius: f32,
    hardness: f32,
    add: bool,
    opacity: Option<f32>,
) -> Stroke {
    Stroke {
        points: points.to_vec(),
        radius,
        hardness,
        mode: if add {
            StrokeMode::Add
        } else {
            StrokeMode::Subtract
        },
        opacity,
    }
}

/// The layer that shows `band`.
fn layer_of(document: &Document, band: &str) -> Uuid {
    document
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, LayerSource::Band { band: shown } if shown == band))
        .map(|layer| layer.id)
        .unwrap_or_else(|| panic!("a layer of {band}"))
}

/// Puts `member` into `group`, at the top of its members.
fn join(document: &mut Document, member: Uuid, group: Uuid) {
    let at = document
        .layers()
        .iter()
        .position(|layer| layer.id == group)
        .expect("the group");
    assert!(document.place_layer(member, at, Some(group)));
}

/// A store and a document that between them use everything a render
/// draws, and the folder of the document's files:
///
/// - every operation marked Drawn in [`RENDERED`], on an input, on one
///   layer or on the picture, and heals of a layer and of the picture, one
///   with a stored match;
/// - every blend mode; a group, a group that passes through, and a layer
///   clipped to the one beneath it;
/// - a painted mask with strokes that add and take away, two shared masks
///   of both shapes, one inverted and one behind a painted mask as well,
///   and range masks on an adjustment and on a Finish step;
/// - an Output stretch resolved from the picture, one with layers above
///   it, and Tone with Texture, which measures the picture's noise;
/// - stars stretched and reduced, a layered stretch, a narrowband balance;
/// - a layer that shows a file, HDR with headroom, and a turned crop.
fn everything(folder: &Path) -> (Document, PathBuf, PathBuf) {
    let (width, height) = FRAME;
    let pixel = crate::render_tests::starless_and_stars(width, height, 3);
    let lines = sky(width, height);
    let store = write_store(folder, width, height, &EVERY_INPUT, &|channel, x, y| {
        match channel {
            0..6 => pixel(channel, x, y),
            // The lines' own nebula, off the middle of the frame.
            _ => lines(channel - 6, (x + 60) % width, (y + 40) % height),
        }
    });
    let mut document = bare(document(&EVERY_INPUT));

    // The Stretch stage: red, green and blue have the layered stretch an
    // input started with before it had Faint light; the lines have a stretch each, one of them
    // resolved from the band; the stars have Seiza's star stretch.
    let stretch_of = |document: &Document, band: &str| {
        document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::STRETCH && step.band.as_deref() == Some(band))
            .map(|step| step.id)
            .unwrap_or_else(|| panic!("a stretch of {band}"))
    };
    for (band, kind) in [("ha", "asinh"), ("oiii", "auto-mtf")] {
        let step = stretch_of(&document, band);
        document.set_step_settings(
            step,
            json!({ "color_strategy": "linked", "model": crate::scene::new_stretch(kind) }),
        );
    }
    for band in ["red", "green", "blue"] {
        let step = stretch_of(&document, band);
        document.set_step_settings(
            step,
            json!({
                "color_strategy": "linked",
                "model": crate::studio_model::starting_stretch("layered-hdr"),
            }),
        );
    }
    let end = document.stage(StageKind::Stretch).steps.len();
    let mut star_stretch = crate::render_tests::rgb_star_stretch();
    if let StepKind::Operation { settings, .. } = &mut star_stretch.kind {
        settings["amount"] = json!(6.0);
    }
    document
        .insert_step(StageKind::Stretch, end, star_stretch)
        .unwrap();
    let mut balance = crate::scene::operation(op::NARROWBAND, Accepts::Either);
    let mut settings = crate::studio_model::starting_balance();
    settings["oiii_boost"] = json!(1.6);
    if let StepKind::Operation { settings: held, .. } = &mut balance.kind {
        *held = json!({ "balance": settings });
    }
    document
        .insert_step(StageKind::Stretch, 0, balance)
        .unwrap();

    // The layers, bottom first: blue, green and red; an Output stretch of
    // those three, which has layers above it; the stars, reduced, in a
    // group; the lines in a group, OIII clipped to H-alpha's painted mask;
    // H-alpha again in a group that passes through, behind a shared mask;
    // OIII again, darkening.
    let (red, green, blue) = (
        layer_of(&document, "red"),
        layer_of(&document, "green"),
        layer_of(&document, "blue"),
    );
    document.layer_mut(blue).unwrap().blend = BlendMode::Normal;
    document.layer_mut(green).unwrap().blend = BlendMode::Add;
    document.layer_mut(red).unwrap().blend = BlendMode::Add;
    // A heal of red alone, and an adjustment of green alone.
    document
        .insert_layer_step(
            red,
            StepRecord::new(StepKind::Heal {
                stroke: stroke(&[[300.0, 90.0], [320.0, 100.0]], 9.0, 0.6, true, None),
                offset: [-40, 25],
                shift: vec![0.01, 0.0, 0.0],
                matched: None,
            }),
        )
        .unwrap();
    document
        .insert_layer_step(green, picture_step(own::EXPOSURE, json!({ "amount": 0.8 })))
        .unwrap();
    let above_color = document
        .layers()
        .iter()
        .position(|layer| layer.id == red)
        .unwrap()
        + 1;
    document
        .insert_layer(
            above_color,
            adjustment_layer(crate::render_tests::automatic_output_stretch()),
        )
        .unwrap();

    let stars = ["red@stars", "green@stars", "blue@stars"].map(|band| layer_of(&document, band));
    let star_group = document.group_layer(stars[0]).unwrap();
    join(&mut document, stars[1], star_group);
    join(&mut document, stars[2], star_group);
    {
        let group = document.layer_mut(star_group).unwrap();
        group.name = "Stars".to_string();
        group.blend = BlendMode::Screen;
        group.star_reduction = 0.6;
    }
    // One of them has its own amount, in place of the group's.
    document.layer_mut(stars[2]).unwrap().star_reduction = 0.3;

    let ha = document.add_layer_showing("ha", None, 0.0, 0.8, BlendMode::Lighten);
    let oiii = document.add_layer_showing("oiii", None, 180.0, 0.8, BlendMode::Luminance);
    let line_group = document.group_layer(ha).unwrap();
    join(&mut document, oiii, line_group);
    {
        let group = document.layer_mut(line_group).unwrap();
        group.name = "Lines".to_string();
        group.blend = BlendMode::Lighten;
        group.opacity = 0.9;
    }
    for painted in [
        stroke(&[[150.0, 120.0], [330.0, 240.0]], 110.0, 0.4, true, None),
        stroke(&[[200.0, 150.0]], 30.0, 1.0, false, None),
        stroke(
            &[[260.0, 200.0], [300.0, 210.0]],
            40.0,
            0.5,
            true,
            Some(0.5),
        ),
        stroke(&[[180.0, 230.0]], 25.0, 0.8, false, Some(0.3)),
    ] {
        document.paint_layer_mask(ha, painted).unwrap();
    }
    document.set_mask_blur(ha, 3.0);
    {
        let layer = document.layer_mut(oiii).unwrap();
        layer.clipped = true;
        layer.opacity = 0.7;
    }

    let again = document.add_layer_showing("ha", None, 30.0, 0.6, BlendMode::Normal);
    let through = document.group_layer(again).unwrap();
    {
        let group = document.layer_mut(through).unwrap();
        group.name = "Through".to_string();
        group.pass_through = true;
        group.opacity = 0.8;
    }
    let mut signal = SharedMask::new(vec!["oiii".to_string()]);
    signal.touch_ups = vec![
        stroke(&[[100.0, 300.0]], 30.0, 1.0, true, None),
        stroke(&[[400.0, 60.0]], 30.0, 1.0, false, None),
    ];
    let signal = document.add_mask(signal);
    assert!(document.set_layer_shared_mask(again, Some((signal, false))));
    document.layer_mut(again).unwrap().opacity = 0.6;
    let darker = document.add_layer_showing("oiii", None, 200.0, 0.5, BlendMode::Darken);
    document.layer_mut(darker).unwrap().opacity = 0.5;
    // The two blends that add contrast from a layer, the second above a
    // black point of its own.
    let soft = document.add_layer_showing("ha", None, 40.0, 0.6, BlendMode::SoftLight);
    document.layer_mut(soft).unwrap().opacity = 0.7;
    let over = document.add_layer_showing("oiii", None, 47.0, 0.8, BlendMode::Overlay);
    document.layer_mut(over).unwrap().opacity = 0.6;
    document
        .insert_layer_step(
            over,
            picture_step(
                own::BLACK_POINT,
                settings_with(own::BLACK_POINT, json!({ "amount": 0.2 })),
            ),
        )
        .unwrap();

    // The picture's steps, in the order they apply.
    let on_picture = |document: &mut Document,
                      operation: &str,
                      changes: serde_json::Value,
                      mask: Option<MaskRecord>,
                      opacity: f32| {
        let mut step = picture_step(operation, settings_with(operation, changes));
        step.mask = mask;
        let layer = document.add_picture_step(step);
        document.layer_mut(layer).unwrap().opacity = opacity;
        layer
    };
    let range = |low: f32, high: f32| {
        Some(MaskRecord::Range {
            low,
            high,
            feather: 0.1,
        })
    };
    on_picture(
        &mut document,
        own::EXPOSURE,
        json!({ "amount": 0.7 }),
        range(0.0, 0.5),
        1.0,
    );
    on_picture(
        &mut document,
        own::CURVES,
        json!({ "amount": 0.6 }),
        None,
        0.8,
    );
    on_picture(
        &mut document,
        own::SATURATION,
        json!({ "amount": 1.6 }),
        None,
        1.0,
    );
    on_picture(
        &mut document,
        op::GREEN_REDUCTION,
        json!({ "amount": 0.8 }),
        None,
        1.0,
    );
    // A heal of the picture, matched to the place healed along its stroke.
    let heal = StepRecord::new(StepKind::Heal {
        stroke: stroke(&[[96.0, 108.0], [110.0, 112.0]], 10.0, 0.7, true, None),
        offset: [50, 10],
        shift: vec![0.0; 3],
        matched: Some(HealSurface {
            origin: [96.0, 108.0],
            axis: [0.96, 0.28],
            length: 14.6,
            half_width: 10.0,
            left: vec![[0.01, 0.0, -0.01], [0.02, 0.01, 0.0], [0.0, 0.0, 0.01]],
            right: vec![[-0.01, 0.0, 0.0], [0.0, 0.02, 0.01], [0.01, 0.01, 0.0]],
        }),
    });
    document.add_picture_step(heal);
    document.add_picture_step(crate::render_tests::automatic_output_stretch());
    on_picture(
        &mut document,
        own::TONE,
        json!({ "exposure": 0.2, "contrast": 0.2, "texture": 0.5, "vibrance": 0.3 }),
        None,
        1.0,
    );
    on_picture(
        &mut document,
        own::TONE_CURVE,
        json!({ "lights": 0.3, "shadows": -0.2, "points": [[0.0, 0.0], [0.4, 0.45], [1.0, 1.0]] }),
        None,
        1.0,
    );
    on_picture(
        &mut document,
        own::COLOR_MIXER,
        json!({ "red_saturation": -0.3, "aqua_hue": 0.2, "blue_luminance": 0.2 }),
        None,
        1.0,
    );
    on_picture(
        &mut document,
        own::COLOR_GRADING,
        json!({ "shadows_hue": 220.0, "shadows_saturation": 0.4, "highlights_luminance": 0.1 }),
        range(0.2, crate::scene::RANGE_BRIGHTEST),
        0.9,
    );
    on_picture(
        &mut document,
        own::MULTISCALE_HDR,
        json!({ "amount": 0.7, "scale": 24.0 }),
        None,
        1.0,
    );
    on_picture(
        &mut document,
        op::OUTPUT_STRETCH,
        json!({ "model": {
            "type": "ghs", "stretch_factor": 1.5, "local_intensity": 3.0,
            "symmetry_point": 0.3, "protect_shadows": 0.0, "protect_highlights": 1.0,
            "black": 0.0, "white": 1.0,
        }}),
        None,
        0.9,
    );
    on_picture(
        &mut document,
        own::HDR_TO_SDR,
        json!({ "starts_at": 0.7, "detail": 0.3 }),
        None,
        0.5,
    );
    on_picture(
        &mut document,
        own::WHITE_BALANCE,
        json!({ "temperature": 0.3, "tint": -0.2 }),
        None,
        0.8,
    );
    on_picture(
        &mut document,
        own::UNSHARP_MASK,
        json!({ "amount": 1.5, "radius": 1.5, "masking": 0.2 }),
        None,
        1.0,
    );
    // A glow of the bright parts, at part strength.
    on_picture(
        &mut document,
        own::GLOW,
        json!({ "amount": 0.5, "radius": 3.0, "black_point": 0.3 }),
        None,
        0.9,
    );
    // The color smoothed, up to a brightness.
    on_picture(
        &mut document,
        own::COLOR_NOISE,
        json!({ "amount": 0.8, "radius": 3.0, "protect_above": 0.9 }),
        None,
        0.8,
    );
    // Contrast raised within a window.
    on_picture(
        &mut document,
        own::LOCAL_EQUALIZATION,
        json!({ "amount": 0.6, "limit": 2.5, "radius": 16.0 }),
        None,
        0.7,
    );
    // The top of the range brought under a level, at part strength.
    on_picture(
        &mut document,
        own::COMPRESS_HIGHLIGHTS,
        json!({ "ceiling": 0.9, "knee": 0.6 }),
        None,
        0.7,
    );
    // Pixel math of the picture beneath and of two inputs by name.
    on_picture(
        &mut document,
        own::PIXEL_MATH,
        json!({
            "mode": "split", "red": "r", "green": "mean(g, g, Ha)", "blue": "b + 0.1 * OIII * ~r",
        }),
        None,
        0.6,
    );

    // A file on top, multiplied in at part strength behind the inverse of
    // a second shared mask, and behind a painted mask as well.
    let files = folder.join("picture.files");
    let file = document.add_file_layer(
        "Retouched",
        crate::render_tests::layer_file(&files, FRAME, [0.9, 0.7, 0.5]),
    );
    let mut both = SharedMask::new(vec!["ha".to_string(), "oiii".to_string()]);
    both.shape = MaskShape::Value;
    both.reach = 0.7;
    both.grow = 3.0;
    both.smoothing = 2.0;
    let both = document.add_mask(both);
    {
        let layer = document.layer_mut(file).unwrap();
        layer.blend = BlendMode::Multiply;
        layer.opacity = 0.5;
    }
    document
        .paint_layer_mask(file, stroke(&[[240.0, 180.0]], 200.0, 0.3, true, None))
        .unwrap();
    assert!(document.set_layer_shared_mask(file, Some((both, true))));

    document.headroom = Some(1.5);
    document.hdr_knee = Some(0.7);
    document.crop = CropRecord::Region {
        x: 40,
        y: 30,
        width: 380,
        height: 280,
        angle: 7.0,
    };
    (document, store, files)
}

/// The SHA-256 of a picture's samples, each as the four bytes of its
/// 32-bit float, least significant first.
fn digest(rendered: &Rendered) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes(rendered))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn render_with_files(document: &Document, store: &Path, files: &Path, place: &Place) -> Rendered {
    crate::render::render_document(
        document,
        store,
        &crate::render::FilesFolder(files.to_path_buf()),
        &crate::render::ResultsBeside(store.to_path_buf()),
        place,
        &crate::render::RenderDocument::default(),
    )
    .unwrap()
}

/// The layer named `name`.
fn named(document: &Document, name: &str) -> Uuid {
    document
        .layers()
        .iter()
        .find(|layer| layer.name == name)
        .map(|layer| layer.id)
        .unwrap_or_else(|| panic!("a layer named {name}"))
}

/// Whether a layer's blend mode changes the picture. The lowest layer of
/// the stack or of a group has nothing beneath it to blend with, and the
/// members of a group that passes through blend each by their own mode.
fn blend_matters(document: &Document, layer: &crate::studio_model::LayerRecord) -> bool {
    let layers = document.layers();
    let at = layers
        .iter()
        .position(|other| other.id == layer.id)
        .expect("a layer of the document");
    let through = |id: Uuid| {
        layers
            .iter()
            .any(|group| group.id == id && group.pass_through)
    };
    // What a layer blends with: a pixel layer beneath it in its group, or
    // anything beneath the group it passes through.
    let beneath = layers[..at]
        .iter()
        .any(|other| other.group == layer.group && !other.source.is_adjustment() && other.visible);
    !layer.source.is_adjustment()
        && !layer.pass_through
        && (beneath || layer.group.is_some_and(through))
}

/// One part of [`everything`] taken away or changed, by what it is.
type Change = (String, Box<dyn Fn(&mut Document) + Send + Sync>);

/// Each part of [`everything`], as the change that takes it away. A render
/// that does not draw a part gives the same picture with and without it.
fn parts_of_everything(document: &Document) -> Vec<Change> {
    fn change(what: &str, apply: impl Fn(&mut Document) + Send + Sync + 'static) -> Change {
        (what.to_string(), Box::new(apply))
    }
    let on_layer = |what: &str, layer: Uuid, apply: fn(&mut crate::studio_model::LayerRecord)| {
        change(what, move |document: &mut Document| {
            apply(document.layer_mut(layer).expect("the layer"))
        })
    };
    let ha = named(document, "Lines");
    let ha = document
        .group_members(ha)
        .find(|layer| !layer.clipped)
        .map(|layer| layer.id)
        .expect("H-alpha in its group");
    let oiii = layer_of(document, "oiii");
    let again = document
        .group_members(named(document, "Through"))
        .next()
        .map(|layer| layer.id)
        .expect("the member that passes through");
    let file = named(document, "Retouched");
    let stars = named(document, "Stars");
    let blue_stars = layer_of(document, "blue@stars");
    let mut changes = vec![
        on_layer(
            "the group that passes through",
            named(document, "Through"),
            |layer| layer.pass_through = false,
        ),
        on_layer("the clip of OIII to H-alpha", oiii, |layer| {
            layer.clipped = false
        }),
        on_layer("H-alpha's painted mask", ha, |layer| layer.mask = None),
        on_layer("the blur of H-alpha's painted mask", ha, |layer| {
            if let Some(MaskRecord::Painted(mask)) = &mut layer.mask {
                mask.blur = 0.0;
            }
        }),
        on_layer(
            "the strokes that take away, and the ones at part strength",
            ha,
            |layer| {
                if let Some(MaskRecord::Painted(mask)) = &mut layer.mask {
                    mask.strokes.truncate(1);
                }
            },
        ),
        on_layer("the shared mask of one input", again, |layer| {
            layer.mask = None
        }),
        on_layer(
            "the inverse of the shared mask of two inputs",
            file,
            |layer| {
                if let Some(MaskRecord::Shared { inverted, .. }) = &mut layer.mask {
                    *inverted = false;
                }
            },
        ),
        on_layer("the painted mask behind a shared mask", file, |layer| {
            layer.painted_too = None
        }),
        on_layer("the file layer", file, |layer| layer.visible = false),
        on_layer("the group's star reduction", stars, |layer| {
            layer.star_reduction = 0.0
        }),
        on_layer("a layer's own star reduction", blue_stars, |layer| {
            layer.star_reduction = 0.0
        }),
        change(
            "the touch-ups of a shared mask",
            |document: &mut Document| {
                let mask = document.masks()[0].id;
                document.mask_mut(mask).unwrap().touch_ups.clear();
            },
        ),
        change("the shape of a shared mask", |document: &mut Document| {
            let mask = document.masks()[1].id;
            document.mask_mut(mask).unwrap().shape = MaskShape::PowerOfInverse;
        }),
        change("the headroom", |document: &mut Document| {
            document.headroom = None
        }),
        change("the knee", |document: &mut Document| {
            document.hdr_knee = None
        }),
        change("the crop's turn", |document: &mut Document| {
            if let CropRecord::Region { angle, .. } = &mut document.crop {
                *angle = 0.0;
            }
        }),
        change("the crop", |document: &mut Document| {
            document.crop = CropRecord::Whole
        }),
    ];
    // Each step of an input and of one layer, turned off.
    let own_steps = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .filter(|step| {
            // The stretch of an input no layer shows changes nothing, and
            // the stars are stretched by the Star stretch, not their own.
            step.band
                .as_deref()
                .is_none_or(|band| EVERY_INPUT.contains(&band) && !band.is_stars())
        })
        .map(|step| (StageKind::Stretch, step))
        .chain(
            document
                .layers()
                .iter()
                .flat_map(|layer| &layer.steps)
                .map(|step| (StageKind::Combine, step)),
        );
    for (stage, step) in own_steps {
        let id = step.id;
        let what = format!(
            "{} of {} ({stage:?})",
            step.kind.name(),
            step.band.as_deref().unwrap_or("a layer")
        );
        changes.push(change(&what, move |document: &mut Document| {
            assert!(document.set_step_enabled(id, false));
        }));
    }
    for layer in document.layers() {
        let id = layer.id;
        // Each step of the picture, with its layer hidden.
        if let Some(step) = layer.source.adjustment_step() {
            let what = format!("{} on the picture", step.kind.name());
            changes.push(on_layer(&what, id, |layer| layer.visible = false));
            if matches!(layer.mask, Some(MaskRecord::Range { .. })) {
                let what = format!("the range mask of {}", step.kind.name());
                changes.push(on_layer(&what, id, |layer| layer.mask = None));
            }
            if matches!(
                step.kind,
                StepKind::Heal {
                    matched: Some(_),
                    ..
                }
            ) {
                changes.push(change(
                    "the match of the picture's heal",
                    move |document: &mut Document| {
                        let step = document
                            .layers()
                            .iter()
                            .find(|layer| layer.id == id)
                            .and_then(|layer| layer.source.adjustment_step())
                            .map(|step| step.id)
                            .unwrap();
                        assert!(document.set_heal(step, [50, 10], None));
                    },
                ));
            }
            continue;
        }
        // Each blend mode, as the layer that has it given another.
        if !blend_matters(document, layer) {
            continue;
        }
        let what = format!("the blend {:?} of {}", layer.blend, layer.name);
        changes.push(match layer.blend {
            BlendMode::Normal => on_layer(&what, id, |layer| layer.blend = BlendMode::Add),
            _ => on_layer(&what, id, |layer| layer.blend = BlendMode::Normal),
        });
    }
    changes
}

/// [`everything`] uses each blend mode.
#[test]
fn the_document_with_everything_has_every_blend_mode() {
    let folder = tempfile::tempdir().unwrap();
    let (document, _, _) = everything(folder.path());
    for mode in BlendMode::ALL {
        assert!(
            document
                .layers()
                .iter()
                .any(|layer| layer.blend == mode && blend_matters(&document, layer)),
            "{mode:?} is on no layer whose blend changes the picture"
        );
    }
    // And each operation a render draws.
    for (operation, drawing) in rendered() {
        let used = document
            .stages()
            .iter()
            .flat_map(|stage| &stage.steps)
            .chain(document.layers().iter().flat_map(|layer| &layer.steps))
            .chain(document.picture_steps())
            .any(|step| step.kind.name() == operation && step.enabled);
        assert!(
            used || drawing != Drawing::Drawn,
            "{operation} is not in the document"
        );
    }
}

/// Every part of the document with everything is drawn: nothing is listed
/// as not drawn, and the picture changes when any one part is taken away.
/// A part the render passed over without saying so fails here.
#[test]
fn every_part_of_the_document_with_everything_changes_the_picture() {
    use rayon::prelude::*;
    let folder = tempfile::tempdir().unwrap();
    let (document, store, files) = everything(folder.path());
    let whole = render_with_files(&document, &store, &files, &Place::Final);
    clean(&whole, "the document with everything");
    let whole = bytes(&whole);
    let same: Vec<String> = parts_of_everything(&document)
        .par_iter()
        .filter_map(|(what, apply)| {
            let mut changed = document.clone();
            apply(&mut changed);
            let rendered = render_with_files(&changed, &store, &files, &Place::Final);
            (bytes(&rendered) == whole).then(|| what.clone())
        })
        .collect();
    assert!(
        same.is_empty(),
        "the picture is the same without: {same:#?}"
    );
}

/// The picture [`everything`] renders to: the SHA-256 of its samples
/// ([`digest`]), for each kind of computer it has been rendered on, as the
/// processor's architecture and the operating system.
///
/// # When to change a digest
///
/// Only with a change that is meant to alter what a render draws, and in
/// the same change as the version that tells PSF Guard's server to render
/// its pictures again: [`crate::SCENE_VERSION`] for a change in this
/// crate, or a Seiza release with another `seiza_compose::OUTPUT_VERSION`.
/// [`PINNED_AT`] records the two versions the digests were taken at, and
/// the test fails when a digest moves while both stand. A digest that
/// moves with no such change is a render that draws differently from the
/// release before it: find out why before touching this.
///
/// The same store and document give the same bytes on one computer and
/// one build. Another processor or another system's mathematics library
/// may round differently, so a computer of a kind not listed here checks
/// the pixels in [`EVERYTHING_AT`] within a tolerance and prints its
/// digest. Add it to this list from a build of a commit whose digest is
/// known to be right on a listed computer.
///
/// A digest also changes when [`everything`] gains a part, as it does
/// with each new operation. Take the new digest in a change that adds
/// only that part, after the old digest passed on the same build, so the
/// change of pixels is the new part's alone. Compress highlights was added
/// so on 2026-12-02, the Soft light and Overlay blends with a Black point
/// on 2026-12-09, and Glow, a shared mask grown by 3 pixels, Color noise
/// reduction and Local histogram equalization on 2026-12-10. On 2026-12-10 layers' colors also moved from Display P3 to
/// Rec. 2020, which made every color layer more saturated.
const PINNED: [(&str, &str, &str); 1] = [(
    "aarch64",
    "macos",
    "98f4dad81ddc2ad747bda7bf3919a79c94850aa07691bd51a45acbc65d19c525",
)];

/// [`crate::SCENE_VERSION`] and `seiza_compose::OUTPUT_VERSION` when
/// [`PINNED`] was taken. Seiza's output version went from 0.5.0 to 0.13.0
/// when its color calibration began to read Gaia DR4 catalogs, and the
/// Seiza 0.70 release numbered that output 0.14.0; the digest stayed the
/// same through both.
const PINNED_AT: (&str, &str) = ("6", "0.14.0");

/// A few pixels of the picture [`everything`] renders to: the sky, the
/// nebula's middle and side, and a place under the file layer's mask.
/// Every computer checks these within [`EVERYTHING_WITHIN`].
const EVERYTHING_AT: [((usize, usize), [f32; 3]); 4] = [
    ((20, 20), [0.6428606, 0.6427257, 0.07763037]),
    ((190, 140), [0.85226524, 0.8571295, 0.27875626]),
    ((150, 110), [0.84861183, 0.8850896, 0.00723276]),
    ((300, 60), [0.26150808, 0.34548673, 0.01592]),
];

/// How far a pixel of [`EVERYTHING_AT`] may be from its value on a
/// computer whose digest is not pinned.
const EVERYTHING_WITHIN: f32 = 2e-3;

/// The document with everything renders to the bytes pinned for this kind
/// of computer, with nothing listed as not drawn. See [`PINNED`] for when
/// a digest may change.
#[test]
fn the_document_with_everything_renders_to_the_pinned_bytes() {
    let folder = tempfile::tempdir().unwrap();
    let (document, store, files) = everything(folder.path());
    let rendered = render_with_files(&document, &store, &files, &Place::Final);
    clean(&rendered, "the document with everything");
    assert_eq!((rendered.image.width, rendered.image.height), (380, 280));
    assert!(!rendered.gray);
    // A document read back from its JSON renders to the same bytes.
    let reread = Document::from_json(&document.to_json()).unwrap();
    let found = digest(&rendered);
    assert_eq!(
        digest(&render_with_files(&reread, &store, &files, &Place::Final)),
        found
    );
    for ((x, y), expected) in EVERYTHING_AT {
        let pixel = crate::render_tests::at(&rendered, x, y);
        assert!(
            crate::render_tests::close(pixel, expected, EVERYTHING_WITHIN),
            "{x},{y}: {pixel:?}, and {expected:?} is pinned"
        );
    }
    let versions = (crate::SCENE_VERSION, seiza_compose::OUTPUT_VERSION);
    let computer = (std::env::consts::ARCH, std::env::consts::OS);
    let pinned = PINNED
        .iter()
        .find(|(arch, os, _)| (*arch, *os) == computer)
        .map(|(_, _, digest)| *digest);
    match pinned {
        Some(pinned) if versions == PINNED_AT => assert_eq!(
            found, pinned,
            "the render draws other pixels than the pinned ones, and neither SCENE_VERSION \
             nor Seiza's OUTPUT_VERSION has changed: see PINNED for what to do"
        ),
        Some(pinned) => assert_eq!(
            found, pinned,
            "SCENE_VERSION or Seiza's OUTPUT_VERSION is no longer {PINNED_AT:?}: when the \
             change of pixels is meant, pin the new digest and set PINNED_AT to {versions:?}"
        ),
        None => eprintln!(
            "no digest is pinned for {computer:?}; this render's is {found}, at {versions:?}"
        ),
    }
    // The versions the digests were taken at are the ones in force, so a
    // version raised without looking at the digests is noticed.
    assert_eq!(
        versions, PINNED_AT,
        "the versions changed: check the pinned digests and set PINNED_AT"
    );
}
