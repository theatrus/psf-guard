//! Every stretch and every adjustment a document can hold, rendered by
//! Seiza on the CPU and on the GPU from the same resolved picture, and
//! held together: the canvas draws with the GPU and a file is written by
//! the CPU, so a step the two draw differently shows one picture and
//! saves another.
//!
//! These need a GPU and the `gpu` feature. Without a GPU they check
//! nothing and say so.

use crate::render_tests::{
    bare, document, picture_step, render, sky, stretch_inputs_with, write_store,
};
use crate::studio_model::{flow_operations, Document, InHand, Place, StepTarget};
use seiza_compose::gpu::{render_gpu, GpuContext, GpuInput, GpuScene};
use seiza_compose::picture::Picture;
use seiza_compose::render::{ImageSink, RenderOptions, Source};
use seiza_compose::ReferenceRegion;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::time::Instant;

/// The GPU's render of the picture a test's thread rendered last.
struct Twin {
    context: GpuContext,
    drawn: Option<Result<Vec<f32>, String>>,
    /// What the GPU says it draws differently from the CPU.
    left_out: Vec<String>,
    seconds: f64,
}

thread_local! {
    /// Set by a test that wants the GPU's render beside the CPU's.
    static TWIN: RefCell<Option<Twin>> = const { RefCell::new(None) };
}

/// Renders `region` of `picture` on the GPU too, when the thread's test
/// asked for it. The render of the finished picture is the last one a
/// document's render makes, so it is the one a test finds.
pub(crate) fn draw_twin(picture: &Picture, source: &dyn Source, region: ReferenceRegion) {
    TWIN.with_borrow_mut(|twin| {
        let Some(twin) = twin else {
            return;
        };
        let inputs = picture.inputs();
        let placed: Vec<GpuInput> = (0..inputs.iter().max().map_or(0, |last| last + 1))
            .map(|layer| GpuInput { layer, scale: 1.0 })
            .collect();
        twin.left_out = GpuScene::new(picture, &placed).left_out.clone();
        let sink = ImageSink::new(region);
        let started = Instant::now();
        let drawn = render_gpu(
            picture,
            source,
            region,
            &sink,
            &twin.context,
            &RenderOptions::default(),
        )
        .map_err(|error| error.to_string())
        .and_then(|()| sink.into_image().map_err(|error| error.to_string()))
        .map(|image| image.data);
        twin.seconds = started.elapsed().as_secs_f64();
        twin.drawn = Some(drawn);
    });
}

/// How far the GPU's render of a document is from the CPU's.
#[derive(Debug)]
struct Gap {
    mean: f32,
    p99: f32,
    largest: f32,
    /// What either render left out, by name.
    left_out: Vec<String>,
    cpu_seconds: f64,
    gpu_seconds: f64,
    /// The CPU's samples.
    cpu: Vec<f32>,
}

/// Renders the finished picture of `document` both ways.
fn gap(document: &Document, store: &std::path::Path) -> Result<Gap, String> {
    let started = Instant::now();
    let cpu = render(document, store, &Place::Final);
    let cpu_seconds = started.elapsed().as_secs_f64();
    let (drawn, mut left_out, gpu_seconds) = TWIN.with_borrow_mut(|twin| {
        let twin = twin.as_mut().expect("the test set the twin");
        (
            twin.drawn.take(),
            std::mem::take(&mut twin.left_out),
            twin.seconds,
        )
    });
    let gpu = drawn.ok_or("the picture was not rendered")??;
    left_out.extend(cpu.not_drawn.iter().map(|words| format!("CPU: {words}")));
    // The document's render clips at the picture's peak and draws a pixel
    // with no input black: the GPU's samples are compared the same way.
    let peak = cpu.peak;
    let mut gaps: Vec<f32> = cpu
        .image
        .data
        .iter()
        .zip(&gpu)
        .map(|(cpu, gpu)| {
            let gpu = if gpu.is_finite() { gpu.min(peak) } else { 0.0 };
            (cpu - gpu).abs()
        })
        .collect();
    if gaps.is_empty() || cpu.image.data.len() != gpu.len() {
        return Err(format!(
            "the CPU drew {} samples and the GPU {}",
            cpu.image.data.len(),
            gpu.len()
        ));
    }
    gaps.sort_by(f32::total_cmp);
    Ok(Gap {
        mean: gaps.iter().sum::<f32>() / gaps.len() as f32,
        p99: gaps[(gaps.len() - 1) * 99 / 100],
        largest: gaps[gaps.len() - 1],
        left_out,
        cpu_seconds: cpu_seconds - gpu_seconds,
        gpu_seconds,
        cpu: cpu.image.data,
    })
}

/// One document to render both ways.
struct Case {
    name: String,
    document: Document,
    /// The document before the case's step was added, which the case must
    /// then differ from: two renders of a step that changes nothing agree
    /// whatever the step does.
    without: Option<Document>,
}

const INPUTS: [&str; 3] = ["ha", "oiii", "sii"];

const STRETCH_KINDS: [&str; 12] = [
    "identity",
    "linear",
    "asinh",
    "percentile-asinh",
    "mtf",
    "ht",
    "ghs",
    "auto-mtf",
    "median-anchor",
    "masked",
    "layered",
    "layered-hdr",
];

/// A stretch of `kind` that changes its samples: the settings a kind
/// starts with leave some kinds as no stretch at all.
fn model(kind: &str) -> Value {
    let mut model = crate::scene::new_stretch(kind);
    let changed = match kind {
        "linear" => json!({ "black": 0.05, "white": 0.8 }),
        "ht" => json!({ "shadows": 0.02, "midtone": 0.2, "highlights": 0.95 }),
        "ghs" => json!({ "stretch_factor": 3.0 }),
        _ => json!({}),
    };
    for (key, value) in changed.as_object().into_iter().flatten() {
        model[key] = value.clone();
    }
    model
}

/// A document of three narrowband inputs, each stretched with `kind`, and
/// no adjustment on top.
fn stretched(kind: &str) -> Document {
    let mut document = bare(document(&INPUTS));
    stretch_inputs_with(&mut document, kind);
    let steps: Vec<_> = document
        .stage(crate::studio_model::StageKind::Stretch)
        .steps
        .iter()
        .filter(|step| step.kind.name() == flow_operations::STRETCH)
        .map(|step| step.id)
        .collect();
    for id in steps {
        document.set_step_settings(
            id,
            json!({ "color_strategy": "linked", "model": model(kind) }),
        );
    }
    document
}

/// Every adjustment and picture step, with settings that change the
/// picture: a step at the settings it starts with may change nothing.
fn adjustments() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        ("Exposure", "Exposure", json!({ "amount": 0.5 })),
        ("Curves", "Curves", json!({ "amount": 0.5 })),
        ("Saturation", "Saturation", json!({ "amount": 1.4 })),
        ("Black point", "Black point", json!({ "amount": 0.3 })),
        (
            "Green reduction",
            "Green reduction",
            json!({ "amount": 0.5 }),
        ),
        (
            "White balance",
            "White balance",
            json!({ "temperature": 0.3, "tint": -0.2 }),
        ),
        (
            "Tone and color, each pixel alone",
            "Tone and color",
            json!({
                "exposure": 0.3, "contrast": 0.2, "highlights": -0.3, "shadows": 0.3,
                "whites": 0.1, "blacks": -0.1, "saturation": 0.2, "vibrance": 0.2,
            }),
        ),
        (
            "Tone and color, with Texture, Clarity and Dehaze",
            "Tone and color",
            json!({ "texture": 0.3, "clarity": 0.4, "dehaze": 0.3 }),
        ),
        (
            "Tone curve",
            "Tone curve",
            json!({ "shadows": 0.2, "darks": -0.2, "lights": 0.3, "highlights": -0.1 }),
        ),
        (
            "Color mixer",
            "Color mixer",
            json!({
                "red_hue": 0.2, "orange_saturation": 0.3, "green_luminance": -0.2,
                "blue_saturation": 0.3, "aqua_hue": -0.2,
            }),
        ),
        (
            "Color grading",
            "Color grading",
            json!({
                "shadows_hue": 0.6, "shadows_saturation": 0.3, "highlights_hue": 0.1,
                "highlights_saturation": 0.3, "midtones_luminance": 0.1, "balance": 0.2,
            }),
        ),
        (
            "Multiscale HDR",
            "Multiscale HDR",
            json!({ "amount": 1.0, "detail": 1.0, "scale": 16.0, "starts_at": 0.05 }),
        ),
        (
            "Multiscale HDR on dark structure",
            "Multiscale HDR",
            json!({ "mode": "dark", "amount": 1.0, "scale": 16.0, "protect_below": 0.0 }),
        ),
        (
            "Tone and color, with scales for Texture and Clarity",
            "Tone and color",
            json!({
                "texture": 0.6, "texture_scale": 8.0, "clarity": 0.7, "clarity_scale": 90.0,
                "shadows": 0.2,
            }),
        ),
        (
            "HDR to SDR",
            "HDR to SDR",
            json!({ "detail": 1.0, "scale": 16.0, "starts_at": 0.05 }),
        ),
        (
            "Unsharp mask",
            "Unsharp mask",
            json!({ "amount": 2.0, "radius": 3.0, "masking": 0.1, "threshold": 0.0 }),
        ),
        (
            "Glow",
            "Glow",
            json!({ "amount": 0.8, "radius": 4.0, "black_point": 0.1 }),
        ),
        (
            "Color noise reduction",
            "Color noise reduction",
            json!({ "amount": 1.0, "radius": 3.0, "protect_above": 1.0 }),
        ),
        (
            "Local histogram equalization",
            "Local histogram equalization",
            json!({ "amount": 1.0, "limit": 3.0, "radius": 16.0 }),
        ),
        (
            "Compress highlights",
            "Compress highlights",
            json!({ "knee": 0.2, "ceiling": 0.6 }),
        ),
        ("Pixel math", "Pixel math", json!({})),
    ]
}

fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for kind in STRETCH_KINDS {
        cases.push(Case {
            name: format!("input stretch: {kind}"),
            document: stretched(kind),
            without: None,
        });
    }
    for kind in STRETCH_KINDS {
        let mut document = stretched("auto-mtf");
        document.add_picture_step(picture_step(
            flow_operations::OUTPUT_STRETCH,
            json!({ "color_strategy": "linked", "model": model(kind) }),
        ));
        cases.push(Case {
            name: format!("output stretch: {kind}"),
            document,
            // Identity changes nothing, a layered stretch is drawn only as
            // an input's, and the picture already has Auto MTF's median.
            without: (!["identity", "layered", "layered-hdr", "auto-mtf"].contains(&kind))
                .then(|| stretched("auto-mtf")),
        });
    }
    for (name, operation, settings) in adjustments() {
        // The steps for a picture with headroom are tried on one.
        let base = || {
            if operation.contains("HDR") {
                let mut document = stretched("layered-hdr");
                document.headroom = Some(2.0);
                document
            } else {
                stretched("auto-mtf")
            }
        };
        let step = || {
            picture_step(
                operation,
                crate::studio_model::filled_settings(operation, &settings),
            )
        };
        // Pixel math reads the picture beneath it and an input by name.
        let written = |document: &mut Document, id| {
            if operation == "Pixel math" {
                document
                    .set_pixel_math(id, "rgb", "$T * 0.5 + 0.25 * g + 0.1 * Ha")
                    .expect("the expression is pixel math");
            }
        };
        // On top of the picture, as an adjustment layer of every layer
        // beneath it.
        let mut document = base();
        let added = step();
        let id = added.id;
        document.add_picture_step(added);
        written(&mut document, id);
        cases.push(Case {
            name: format!("on the picture: {name}"),
            document,
            without: Some(base()),
        });
        // As one layer's own step: the layer with the most green, so an
        // adjustment of one color has something to change.
        let mut document = base();
        let layer = document
            .layers()
            .iter()
            .filter(|layer| !layer.source.is_adjustment())
            .filter_map(|layer| Some((layer.id, layer.color?[1])))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
            .expect("the picture has a band layer");
        let added = step();
        let id = added.id;
        match document.add_step(&StepTarget::Own(layer), added, &InHand::default()) {
            Ok(_) => {
                written(&mut document, id);
                cases.push(Case {
                    name: format!("on one layer: {name}"),
                    document,
                    // A layer of one color has no color to smooth.
                    without: (operation != "Color noise reduction").then(base),
                });
            }
            Err(error) => eprintln!("on one layer: {name}: not added: {error}"),
        }
    }
    cases
}

/// The largest mean and 99th percentile difference a case may have, in
/// samples that run from 0 to 1. Seiza holds its own two renders to
/// these for a picture with smoothed masks.
const MEAN: f32 = 5e-3;
const P99: f32 = 3e-2;
/// The least mean change a step makes to the base picture to count as
/// compared: several times what the two renders differ by.
const CHANGES: f32 = 1e-3;

/// Renders each of `cases` from `store` both ways and prints a line for
/// each. Returns what failed: a case whose renders are too far apart, or
/// whose step changes too little for its renders to be compared.
fn check(store: &std::path::Path, cases: Vec<Case>) -> Vec<String> {
    let mut failed = Vec::new();
    eprintln!(
        "{:58} {:>9} {:>9} {:>9} {:>9} {:>7} {:>7}",
        "case", "mean", "p99", "max", "changes", "CPU ms", "GPU ms"
    );
    for case in cases {
        match gap(&case.document, store) {
            Ok(gap) => {
                // How much the case's step changes the picture.
                let changes = case.without.as_ref().map(|without| {
                    let base = render(without, store, &Place::Final).image.data;
                    gap.cpu
                        .iter()
                        .zip(&base)
                        .map(|(a, b)| (a - b).abs())
                        .sum::<f32>()
                        / base.len() as f32
                });
                if changes.is_some_and(|changes| changes < CHANGES) {
                    failed.push(format!(
                        "{}: the step changes the picture by {:e} only, so its two renders \
                         were not compared",
                        case.name,
                        changes.unwrap_or_default()
                    ));
                }
                eprintln!(
                    "{:58} {:9.2e} {:9.2e} {:9.2e} {:>9} {:7.0} {:7.0}",
                    case.name,
                    gap.mean,
                    gap.p99,
                    gap.largest,
                    changes.map_or_else(|| "-".to_string(), |changes| format!("{changes:.2e}")),
                    gap.cpu_seconds * 1e3,
                    gap.gpu_seconds * 1e3
                );
                for words in &gap.left_out {
                    eprintln!("    left out: {words}");
                }
                if !(gap.mean < MEAN && gap.p99 < P99) {
                    failed.push(format!(
                        "{}: mean {:e}, p99 {:e}, max {:e}",
                        case.name, gap.mean, gap.p99, gap.largest
                    ));
                }
            }
            Err(error) => failed.push(format!("{}: {error}", case.name)),
        }
    }
    failed
}

/// Starts the GPU's render beside the CPU's on this thread. `false`
/// without a GPU.
fn with_twin() -> bool {
    let Some(context) = GpuContext::new() else {
        eprintln!("no GPU: the stretches and adjustments were not checked on one");
        return false;
    };
    TWIN.set(Some(Twin {
        context,
        drawn: None,
        left_out: Vec::new(),
        seconds: 0.0,
    }));
    true
}

#[test]
fn every_stretch_and_adjustment_is_drawn_alike_on_the_cpu_and_the_gpu() {
    if !with_twin() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let store = write_store(folder.path(), 384, 288, &INPUTS, &sky(384, 288));
    let failed = check(&store, cases());
    TWIN.set(None);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Stacks that reach different pixels: the lines are left out together
/// where one of them has no sample, alike on the CPU and the GPU.
#[test]
fn stacks_with_missing_samples_are_drawn_alike_on_the_cpu_and_the_gpu() {
    if !with_twin() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let pixel = sky(384, 288);
    let with_gaps = move |channel: usize, x: usize, y: usize| match INPUTS[channel] {
        "sii" if x < 40 => f32::NAN,
        "oiii" if y < 30 => f32::NAN,
        "ha" if x >= 370 => f32::NAN,
        _ => pixel(channel, x, y),
    };
    let store = write_store(folder.path(), 384, 288, &INPUTS, &with_gaps);
    let mut stretched = bare(document(&INPUTS));
    stretch_inputs_with(&mut stretched, "auto-mtf");
    let whole = {
        let folder = tempfile::tempdir().unwrap();
        let store = write_store(folder.path(), 384, 288, &INPUTS, &sky(384, 288));
        render(&stretched, &store, &Place::Final).image.data
    };
    let gaps = render(&stretched, &store, &Place::Final).image.data;
    assert!(
        whole.iter().zip(&gaps).any(|(a, b)| (a - b).abs() > 0.01),
        "the missing samples change the picture"
    );
    let failed = check(
        &store,
        vec![Case {
            name: "Lines with missing samples".to_string(),
            document: stretched,
            without: None,
        }],
    );
    TWIN.set(None);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A Masked stretch of red, green and blue that color calibration balanced,
/// where each channel follows the luminance they share: in an SDR picture
/// and in an HDR one.
#[test]
fn a_masked_stretch_of_calibrated_colors_is_drawn_alike_on_the_cpu_and_the_gpu() {
    if !with_twin() {
        return;
    }
    let names = ["red", "green", "blue"];
    let folder = tempfile::tempdir().unwrap();
    let store = write_store(folder.path(), 384, 288, &names, &sky(384, 288));
    std::fs::write(
        psf_studio_core::prepare::prepared_record_path(&store),
        r#"{"calibration": {"status": "done", "stars": 12}}"#,
    )
    .unwrap();
    let with = |kind: &str, headroom: Option<f32>| {
        let mut document = bare(document(&names));
        stretch_inputs_with(&mut document, kind);
        document.headroom = headroom;
        document
    };
    let cases = [("SDR", None), ("HDR", Some(2.0))]
        .into_iter()
        .map(|(name, headroom)| Case {
            name: format!("Masked on calibrated colors: {name}"),
            document: with("masked", headroom),
            without: Some(with("auto-mtf", headroom)),
        })
        .collect();
    let failed = check(&store, cases);
    TWIN.set(None);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The Star stretch, which draws the stars a star removal took out of red,
/// green and blue: as it starts, keeping each star's color, and taking the
/// stars into a picture's headroom.
#[test]
fn the_star_stretch_is_drawn_alike_on_the_cpu_and_the_gpu() {
    use crate::render_tests::{rgb_star_stretch, starless_and_stars};
    use crate::studio_model::{
        StageKind, StepKind, STAR_HEADROOM_AMOUNT, STAR_HEADROOM_FROM, STAR_KEEP_COLOR,
    };
    if !with_twin() {
        return;
    }
    let names = [
        "red",
        "green",
        "blue",
        "red@stars",
        "green@stars",
        "blue@stars",
    ];
    let folder = tempfile::tempdir().unwrap();
    let store = write_store(
        folder.path(),
        384,
        288,
        &names,
        &starless_and_stars(384, 288, 3),
    );
    let without = || {
        let mut document = bare(document(&names));
        stretch_inputs_with(&mut document, "auto-mtf");
        document
    };
    let with = |name: &str, headroom: Option<f32>, changed: Value| {
        let mut document = without();
        document.headroom = headroom;
        let mut base = without();
        base.headroom = headroom;
        let end = document.stage(StageKind::Stretch).steps.len();
        let step = rgb_star_stretch();
        let id = step.id;
        document
            .insert_step(StageKind::Stretch, end, step)
            .expect("a Star stretch goes after the stretches");
        let mut settings = match &document.step(id).expect("the step was added").1.kind {
            StepKind::Operation { settings, .. } => settings.clone(),
            StepKind::Heal { .. } => unreachable!(),
        };
        for (key, value) in changed.as_object().into_iter().flatten() {
            settings[key] = value.clone();
        }
        assert!(document.set_step_settings(id, settings));
        Case {
            name: format!("Star stretch: {name}"),
            document,
            without: Some(base),
        }
    };
    let failed = check(
        &store,
        vec![
            with("as it starts", None, json!({})),
            with("keeping star color", None, json!({ STAR_KEEP_COLOR: true })),
            with(
                "into the headroom",
                Some(2.0),
                json!({ STAR_HEADROOM_AMOUNT: 1.0, STAR_HEADROOM_FROM: 0.4 }),
            ),
        ],
    );
    TWIN.set(None);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
