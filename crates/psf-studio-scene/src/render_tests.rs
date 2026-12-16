//! Tests of [`crate::render::render_document`] on stores written here.

use crate::image_steps::Accepts;
use crate::image_steps::{Domain, ImageShape};
use crate::render::{render_document, NoFiles, RenderDocument, Rendered, ResultsBeside};
use crate::studio_model::{
    flow_operations, Document, MemoryImage, Place, StageKind, StepKind, StepRecord, StoreOptions,
    TileStore,
};
use serde_json::json;
use std::path::{Path, PathBuf};

/// A noise value from 0 to 1 that depends only on the pixel and channel.
pub(crate) fn noise(channel: usize, x: usize, y: usize) -> f32 {
    let mut value = (x as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F))
        .wrapping_add((channel as u64).wrapping_mul(0x1656_67B1_9E37_79F9));
    value ^= value >> 29;
    value = value.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value ^= value >> 32;
    (value % 10_000) as f32 / 10_000.0
}

/// A sky with noise and a nebula in the middle, and a few stars, as two
/// parts: dimmer in each later channel, as OIII is beside H-alpha.
pub(crate) fn sky_parts(width: usize, height: usize) -> impl Fn(usize, usize, usize) -> (f32, f32) {
    move |channel, x, y| {
        let (fx, fy) = (x as f32 / width as f32, y as f32 / height as f32);
        let nebula = (-((fx - 0.5).powi(2) + (fy - 0.5).powi(2)) / 0.03).exp();
        let star = |sx: f32, sy: f32| {
            let (dx, dy) = (x as f32 - sx * width as f32, y as f32 - sy * height as f32);
            (-(dx * dx + dy * dy) / 6.0).exp()
        };
        let stars = star(0.2, 0.3) + star(0.7, 0.2) + star(0.8, 0.75) + star(0.3, 0.8);
        let gain = 1.0 / (1.0 + channel as f32);
        (
            200.0 + 30.0 * noise(channel, x, y) + gain * 60.0 * nebula,
            gain * 400.0 * stars,
        )
    }
}

/// The sky with its stars.
pub(crate) fn sky(width: usize, height: usize) -> impl Fn(usize, usize, usize) -> f32 {
    let parts = sky_parts(width, height);
    move |channel, x, y| {
        let (sky, stars) = parts(channel, x, y);
        sky + stars
    }
}

/// The sky as a star removal leaves it: `inputs` channels without their
/// stars, then the stars of each on a noise too faint to see.
pub(crate) fn starless_and_stars(
    width: usize,
    height: usize,
    inputs: usize,
) -> impl Fn(usize, usize, usize) -> f32 {
    let parts = sky_parts(width, height);
    move |channel, x, y| {
        if channel < inputs {
            parts(channel, x, y).0
        } else {
            0.05 * noise(channel, x, y) + parts(channel - inputs, x, y).1
        }
    }
}

/// Writes a store of `names` channels, each pixel from `pixel`, and
/// returns its path.
pub(crate) fn write_store(
    folder: &Path,
    width: usize,
    height: usize,
    names: &[&str],
    pixel: &dyn Fn(usize, usize, usize) -> f32,
) -> PathBuf {
    let channels = names.len();
    let mut samples = Vec::with_capacity(width * height * channels);
    for y in 0..height {
        for x in 0..width {
            for channel in 0..channels {
                samples.push(pixel(channel, x, y));
            }
        }
    }
    let image = MemoryImage::new(
        ImageShape::new(width, height, channels),
        Domain::Linear,
        samples,
    )
    .unwrap();
    let path = folder.join("picture.pgtiles");
    let options = StoreOptions {
        channels: names.iter().map(|name| name.to_string()).collect(),
        ..StoreOptions::new("channels:test")
    };
    TileStore::create(&path, &image, &options).unwrap();
    path
}

pub(crate) fn render(document: &Document, store: &Path, place: &Place) -> Rendered {
    render_document(
        document,
        store,
        &NoFiles,
        &ResultsBeside(store.to_path_buf()),
        place,
        &RenderDocument::default(),
    )
    .unwrap()
}

/// A document over `inputs` with no Linear steps, which a store written
/// here has not run.
pub(crate) fn document(inputs: &[&str]) -> Document {
    let inputs: Vec<String> = inputs.iter().map(|name| name.to_string()).collect();
    let mut document = crate::scene::flow_document(&inputs);
    let linear: Vec<_> = document
        .stage(crate::studio_model::StageKind::Linear)
        .steps
        .iter()
        .map(|step| step.id)
        .collect();
    for id in linear {
        document.remove_step(id);
    }
    document
}

/// The kinds of the planes the final picture of `document` waits for
/// before any is worked out.
fn planes_wanted(document: &Document, store: &Path) -> Vec<crate::derived::DerivedKind> {
    let (_, bands) = crate::store_tiles::open_store(store).unwrap();
    let (mut scene, states) = crate::scene::scene(
        document,
        &bands,
        &Place::Final.view(),
        0,
        None,
        &mut Default::default(),
        &[],
    );
    scene.stretches = std::sync::Arc::new(bands.stretches(&states).unwrap());
    scene
        .missing_planes()
        .into_iter()
        .map(|key| key.kind)
        .collect()
}

/// `document` with every adjustment layer taken off the stack, so the
/// picture is its layers alone.
pub(crate) fn bare(mut document: Document) -> Document {
    let adjustments: Vec<_> = document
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

/// Gives every input's Stretch step the stretch `kind` at Seiza's
/// settings.
pub(crate) fn stretch_inputs_with(document: &mut Document, kind: &str) {
    let steps: Vec<_> = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .filter(|step| step.kind.name() == flow_operations::STRETCH)
        .map(|step| step.id)
        .collect();
    for id in steps {
        document.set_step_settings(
            id,
            json!({
                "color_strategy": "linked",
                "model": crate::studio_model::starting_stretch(kind),
            }),
        );
    }
}

pub(crate) fn picture_step(operation: &str, settings: serde_json::Value) -> StepRecord {
    StepRecord::new(StepKind::Operation {
        operation: operation.to_string(),
        accepts: Accepts::Display,
        settings,
    })
}

pub(crate) fn automatic_output_stretch() -> StepRecord {
    picture_step(
        flow_operations::OUTPUT_STRETCH,
        json!({ "color_strategy": "linked", "model": crate::scene::new_stretch("auto-mtf") }),
    )
}

pub(crate) fn at(rendered: &Rendered, x: usize, y: usize) -> [f32; 3] {
    let from = (y * rendered.image.width + x) * 3;
    [
        rendered.image.data[from],
        rendered.image.data[from + 1],
        rendered.image.data[from + 2],
    ]
}

pub(crate) fn close(a: [f32; 3], b: [f32; 3], within: f32) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= within)
}

pub(crate) fn bytes(rendered: &Rendered) -> Vec<u8> {
    rendered
        .image
        .data
        .iter()
        .flat_map(|value| value.to_bits().to_le_bytes())
        .collect()
}

const NARROWBAND: [&str; 2] = ["ha", "oiii"];
const SIZE: (usize, usize) = (700, 600);

fn narrowband_store(folder: &Path) -> PathBuf {
    write_store(folder, SIZE.0, SIZE.1, &NARROWBAND, &sky(SIZE.0, SIZE.1))
}

/// Each pixel of the H-alpha band, as [`sky`] gives it.
fn ha_samples() -> Vec<f32> {
    let pixel = sky(SIZE.0, SIZE.1);
    (0..SIZE.0 * SIZE.1)
        .map(|at| pixel(0, at % SIZE.0, at / SIZE.0))
        .collect()
}

/// A few pixels to compare: sky, the nebula's middle, its side and a star.
const PLACES: [(usize, usize); 4] = [(10, 10), (350, 300), (300, 250), (141, 181)];

/// An input after its stretch is the band as Seiza stretches it, with the
/// stretch resolved from every pixel of the band.
#[test]
fn an_input_stretch_is_resolved_from_the_whole_band() {
    use seiza_stretch::{SampleDomain, SampleNormalization, StretchAnalysis, StretchConfig};
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let rendered = render(&document, &store, &Place::InputResult("ha".to_string()));
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    assert!(rendered.gray);
    assert_eq!(rendered.peak, 1.0);
    assert_eq!((rendered.image.width, rendered.image.height), SIZE);
    // The same stretch, resolved by Seiza from the band's samples.
    let samples = ha_samples();
    let domain = SampleDomain::PhysicalLinear {
        normalization: SampleNormalization::default(),
    }
    .resolve(&samples, 1)
    .unwrap();
    let unit = domain.apply(&samples, 1).unwrap();
    let analysis = StretchAnalysis::analyze(&unit, 1, 300_000).unwrap();
    let plan = StretchConfig {
        model: serde_json::from_value(crate::scene::new_stretch("auto-mtf")).unwrap(),
        color_strategy: Default::default(),
        max_analysis_samples: 300_000,
    }
    .resolve(&analysis)
    .unwrap();
    let curve = plan.curves()[0];
    // Below the knee the picture is Seiza's curve. Above it the curve rolls
    // off to white at the band's brightest sample, so the picture is no
    // brighter than the curve and no darker than the knee.
    let knee = crate::tone_step::DEFAULT_HDR_KNEE;
    let mut above = 0;
    for (x, y) in PLACES {
        let expected = curve.map(unit[y * SIZE.0 + x]).min(1.0);
        let drawn = at(&rendered, x, y);
        if expected < knee {
            assert!(
                close(drawn, [expected; 3], 1e-5),
                "{x},{y}: {drawn:?} and {expected}"
            );
        } else {
            above += 1;
            assert!(
                drawn[0] <= expected + 1e-5 && drawn[0] >= knee - 1e-3,
                "{x},{y}: {drawn:?} and {expected}"
            );
        }
    }
    assert!(above > 0, "a place above the knee is compared");
}

/// Stacks that reach different pixels. The lines the layers show make one
/// color, which is drawn only where every one of them has a sample; a line
/// no layer shows does not count, and an input viewed alone is whole.
#[test]
fn each_crop_keeps_its_rectangle_and_a_trimmed_crop_not_measured_keeps_every_pixel() {
    use crate::render::{crop_rect, measured_region};
    use crate::store_tiles::MeasuredCrops;
    use crate::studio_model::CropRecord;
    let size = (200, 100);
    let crops = MeasuredCrops {
        automatic: Some([20, 10, 150, 80]),
        trimmed: Some([5, 0, 190, 100]),
    };
    assert_eq!(
        crop_rect(CropRecord::Automatic, crops, size),
        Some([20.0, 10.0, 170.0, 90.0])
    );
    assert_eq!(
        crop_rect(CropRecord::Trimmed, crops, size),
        Some([5.0, 0.0, 195.0, 100.0])
    );
    assert_eq!(crop_rect(CropRecord::Whole, crops, size), None);
    // A drawn crop stays inside the automatic crop, not the trimmed one.
    let drawn = CropRecord::Region {
        x: 0,
        y: 0,
        width: 200,
        height: 100,
        angle: 0.0,
    };
    assert_eq!(
        crop_rect(drawn, crops, size),
        Some([20.0, 10.0, 170.0, 90.0])
    );
    // What the picture's stretches are measured over follows the crop.
    let measured = measured_region(CropRecord::Trimmed, crops, size);
    assert_eq!(
        [measured.x, measured.y, measured.width, measured.height],
        [5, 0, 190, 100]
    );
    // A store prepared before the trimmed crop was recorded.
    let earlier = MeasuredCrops {
        trimmed: None,
        ..crops
    };
    assert_eq!(crop_rect(CropRecord::Trimmed, earlier, size), None);
}

#[test]
fn a_color_is_drawn_where_all_of_its_stacks_have_samples() {
    let (width, height) = (160, 120);
    let names = ["ha", "oiii", "sii"];
    let pixel = sky(width, height);
    // SII has no sample in the left columns, and OIII none in the top
    // rows.
    let with_gaps = move |channel: usize, x: usize, y: usize| match names[channel] {
        "sii" if x < 20 => f32::NAN,
        "oiii" if y < 15 => f32::NAN,
        _ => pixel(channel, x, y),
    };
    let folder = tempfile::tempdir().unwrap();
    let store = write_store(folder.path(), width, height, &names, &with_gaps);
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "auto-mtf");
    let lit = |pixel: [f32; 3]| pixel.iter().all(|channel| *channel > 0.0);
    let rendered = render(&document, &store, &Place::Final);
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    assert!(rendered.image.data.iter().all(|value| value.is_finite()));
    assert_eq!(at(&rendered, 5, 60), [0.0; 3], "where SII has no sample");
    assert_eq!(at(&rendered, 80, 5), [0.0; 3], "where OIII has no sample");
    assert!(lit(at(&rendered, 80, 60)), "where every line has one");
    // An input viewed alone is drawn wherever it has samples.
    let alone = render(&document, &store, &Place::InputResult("ha".to_string()));
    assert!(lit(at(&alone, 5, 60)) && lit(at(&alone, 80, 5)));
    let alone = render(&document, &store, &Place::InputResult("sii".to_string()));
    assert_eq!(at(&alone, 5, 60), [0.0; 3]);
    // With the layers of SII hidden, the other two lines are drawn where
    // SII has no sample.
    let hidden: Vec<_> = document
        .layers()
        .iter()
        .filter(|layer| format!("{:?}", layer.source).contains("sii"))
        .map(|layer| layer.id)
        .collect();
    assert!(!hidden.is_empty(), "the picture has a layer of SII");
    for id in hidden {
        document.layer_mut(id).unwrap().visible = false;
    }
    let without = render(&document, &store, &Place::Final);
    let drawn = at(&without, 5, 60);
    assert!(drawn.iter().any(|channel| *channel > 0.0), "{drawn:?}");
    assert_eq!(at(&without, 80, 5), [0.0; 3], "where OIII has no sample");
}

/// A picture with the Trimmed crop is cut to the rows and columns where
/// some pixel has every stack, and a render measures that rectangle for a
/// store whose record does not have it. PSF Guard's server renders a
/// picture through the same call.
#[test]
fn a_trimmed_picture_is_rendered_and_its_crop_measured_for_an_earlier_store() {
    use crate::studio_model::CropRecord;
    use psf_studio_core::prepare::{prepared_record_path, read_trimmed_crop};
    let (width, height) = (160, 120);
    let names = ["ha", "oiii", "sii"];
    let pixel = sky(width, height);
    // SII has no sample in the left columns and OIII none in the top
    // rows, so no pixel there has every line. H-alpha lacks one corner of
    // what is left, which makes that edge not straight.
    let with_gaps = move |channel: usize, x: usize, y: usize| match names[channel] {
        "sii" if x < 20 => f32::NAN,
        "oiii" if y < 15 => f32::NAN,
        "ha" if x < 50 && y < 40 => f32::NAN,
        _ => pixel(channel, x, y),
    };
    let folder = tempfile::tempdir().unwrap();
    let store = write_store(folder.path(), width, height, &names, &with_gaps);
    // The record of a store prepared before the trimmed crop was measured.
    std::fs::write(prepared_record_path(&store), "{}").unwrap();
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "auto-mtf");
    document.crop = CropRecord::Whole;
    let whole = render(&document, &store, &Place::Final);
    document.crop = CropRecord::Trimmed;
    assert_eq!(read_trimmed_crop(&store), None);
    let trimmed = render(&document, &store, &Place::Final);
    assert!(trimmed.not_drawn.is_empty(), "{:?}", trimmed.not_drawn);
    assert_eq!(read_trimmed_crop(&store), Some([20, 15, 140, 105]));
    assert_eq!((trimmed.image.width, trimmed.image.height), (140, 105));
    // The corner H-alpha lacks stays in the picture, and is black.
    assert_eq!(at(&trimmed, 5, 5), [0.0; 3]);
    let lit = at(&trimmed, 100, 80);
    assert!(lit.iter().all(|channel| *channel > 0.0), "{lit:?}");
    // The stretches are measured over what the crop keeps, so a pixel is
    // close to the whole picture's and need not equal it.
    assert!(
        close(lit, at(&whole, 120, 95), 0.05),
        "{lit:?} and {:?}",
        at(&whole, 120, 95)
    );
    // A second render reads the recorded crop and draws the same picture.
    let again = render(&document, &store, &Place::Final);
    assert_eq!(bytes(&again), bytes(&trimmed));
}

/// Red, green and blue that color calibration balanced share one layered
/// stretch, which reads their luminance, and their mean in the sky: planes
/// worked out from the whole image before the picture is rendered.
#[test]
fn a_layered_stretch_of_calibrated_colors_has_its_planes_worked_out() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    std::fs::write(
        psf_studio_core::prepare::prepared_record_path(&store),
        r#"{"calibration": {"status": "done", "stars": 12}}"#,
    )
    .unwrap();
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "layered-hdr");
    let wanted = planes_wanted(&document, &store);
    assert!(wanted.contains(&crate::derived::DerivedKind::Luminance));
    // Each channel reads the mean of the three in the sky.
    assert!(wanted.contains(&crate::derived::DerivedKind::Average));
    let rendered = render(&document, &store, &Place::Final);
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    let (sky, nebula) = (at(&rendered, 10, 10), at(&rendered, 350, 300));
    assert!(nebula
        .iter()
        .zip(sky)
        .all(|(nebula, sky)| *nebula > sky + 0.15));
    // As this build renders it, kept so a change shows.
    for ((x, y), expected) in PLACES.into_iter().zip(LAYERED_RGB) {
        assert!(
            close(at(&rendered, x, y), expected, 2e-3),
            "{x},{y}: {:?}",
            at(&rendered, x, y)
        );
    }
}

/// Where nebulosity fills all but the left of the frame, Faint light draws
/// the nebula brighter over the same dark sky. Red, green and blue that
/// share a stretch keep their balance, and a stretch saved without the
/// setting draws as one at 0.
#[test]
fn faint_light_brings_out_nebulosity_that_fills_the_frame() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let filled = |channel: usize, x: usize, y: usize| {
        let balance = [1.0, 0.7, 0.4][channel];
        // The nebula brightens from 0.004 to 0.034 across the frame.
        let nebula = if x < SIZE.0 / 8 {
            0.0
        } else {
            0.004 + 0.03 * x as f32 / SIZE.0 as f32
        };
        0.05 + balance * nebula + 0.002 * noise(channel, x, y)
    };
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &filled);
    std::fs::write(
        psf_studio_core::prepare::prepared_record_path(&store),
        r#"{"calibration": {"status": "done", "stars": 12}}"#,
    )
    .unwrap();
    let drawn = |faint_light: Option<f64>| {
        let mut document = bare(document(&names));
        stretch_inputs_with(&mut document, "layered-hdr");
        let steps: Vec<_> = document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .map(|step| (step.id, step.kind.clone()))
            .collect();
        for (id, kind) in steps {
            let StepKind::Operation { mut settings, .. } = kind else {
                continue;
            };
            let model = settings["model"].as_object_mut().unwrap();
            model.remove("faint_light");
            if let Some(faint_light) = faint_light {
                model.insert("faint_light".to_string(), json!(faint_light));
            }
            document.set_step_settings(id, settings);
        }
        let rendered = render(&document, &store, &Place::Final);
        assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
        rendered
    };
    // The mean of an area's pixels, so the noise does not decide.
    let area = |rendered: &Rendered, left: usize| {
        let mut mean = [0.0_f32; 3];
        for y in 100..150 {
            for x in left..left + 20 {
                for (mean, value) in mean.iter_mut().zip(at(rendered, x, y)) {
                    *mean += value / 1000.0;
                }
            }
        }
        mean
    };
    let (saved, none, half, all) = (
        drawn(None),
        drawn(Some(0.0)),
        drawn(Some(0.5)),
        drawn(Some(1.0)),
    );
    assert_eq!(bytes(&saved), bytes(&none));
    let faint = SIZE.0 / 4;
    let [before, after, most] = [&none, &half, &all].map(|rendered| area(rendered, faint));
    assert!(after[0] > before[0] + 0.05, "{before:?} then {after:?}");
    assert!(most[0] > after[0], "{after:?} then {most:?}");
    // The sky stays dark, and the nebula stands further from it.
    let [dark, lit] = [&none, &half].map(|rendered| area(rendered, 10));
    assert!(lit[0] < 0.2, "{lit:?}");
    assert!(
        after[0] - lit[0] > before[0] - dark[0],
        "{dark:?} to {before:?}, then {lit:?} to {after:?}"
    );
    // Red stays the strongest and blue the weakest.
    assert!(after[0] > after[1] && after[1] > after[2], "{after:?}");
}

/// [`a_layered_stretch_of_calibrated_colors_has_its_planes_worked_out`]'s
/// picture at [`PLACES`].
const LAYERED_RGB: [[f32; 3]; 4] = [
    [0.04305809, 0.028636351, 0.01784983],
    [0.69799864, 0.53584194, 0.20497875],
    [0.6454569, 0.263561, 0.28589487],
    [0.99999994, 0.84017074, 0.5709482],
];

/// Red, green and blue that color calibration balanced share one masked
/// stretch too, and each follows their luminance through it: a star keeps
/// the color it has in the stacks.
#[test]
fn a_masked_stretch_of_calibrated_colors_keeps_a_stars_color() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "masked");
    // The halo of the star at 0.2, 0.3 of the picture, two pixels from its
    // center, and how far apart its channels are there.
    let (x, y) = (SIZE.0 / 5 + 2, SIZE.1 * 3 / 10);
    let spread = |pixel: [f32; 3]| (pixel[0] - pixel[2]) / pixel[0];
    // Without color calibration each input is stretched by itself.
    let alone = render(&document, &store, &Place::Final);
    assert!(planes_wanted(&document, &store).is_empty());
    std::fs::write(
        psf_studio_core::prepare::prepared_record_path(&store),
        r#"{"calibration": {"status": "done", "stars": 12}}"#,
    )
    .unwrap();
    let wanted = planes_wanted(&document, &store);
    assert!(wanted.contains(&crate::derived::DerivedKind::Luminance));
    // Each channel follows the mean of the three in the sky.
    assert!(wanted.contains(&crate::derived::DerivedKind::Average));
    let rendered = render(&document, &store, &Place::Final);
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    let star = at(&rendered, x, y);
    // The star is red in the stacks, twice as bright as in green, and is
    // drawn red; each input stretched by itself draws it white.
    assert!(spread(star) > 0.45, "{star:?}");
    assert!(spread(at(&alone, x, y)).abs() < 0.1);
    // In an HDR picture too, where the star's center is above SDR white.
    document.headroom = Some(2.0);
    let hdr = render(&document, &store, &Place::Final);
    assert!(hdr.not_drawn.is_empty(), "{:?}", hdr.not_drawn);
    assert!(spread(at(&hdr, x, y)) > 0.45);
    // The red of the star's center is held at white in an SDR picture and
    // passes it in an HDR one.
    assert!(at(&rendered, x - 2, y)[0] <= 1.0);
    assert!(at(&hdr, x - 2, y)[0] > 1.02);
}

/// A gray sky whose red, green and blue carry noise of their own stays gray
/// on average under a masked stretch of calibrated colors.
#[test]
fn a_masked_stretch_of_calibrated_colors_keeps_a_noisy_sky_gray() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let (width, height) = (384, 288);
    // The same stars in every channel, so only the noise differs.
    let parts = sky_parts(width, height);
    let store = write_store(
        folder.path(),
        width,
        height,
        &names,
        &move |channel, x, y| 200.0 + 60.0 * noise(channel, x, y) + parts(0, x, y).1,
    );
    std::fs::write(
        psf_studio_core::prepare::prepared_record_path(&store),
        r#"{"calibration": {"status": "done", "stars": 12}}"#,
    )
    .unwrap();
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "masked");
    let rendered = render(&document, &store, &Place::Final);
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    let mut sums = [0.0_f64; 3];
    for pixel in rendered.image.data.as_chunks::<3>().0 {
        for (sum, value) in sums.iter_mut().zip(pixel) {
            *sum += f64::from(*value);
        }
    }
    let lean = (sums[1] - (sums[0] + sums[2]) / 2.0) / sums[1];
    assert!(lean.abs() < 0.005, "{lean}");
}

/// The red light within 8 pixels of the star at 140, 180.
fn star_light(rendered: &Rendered) -> f32 {
    let mut sum = 0.0;
    for y in 172..189 {
        for x in 132..149 {
            sum += at(rendered, x, y)[0];
        }
    }
    sum
}

/// Stars a tool took out of red, green and blue, with a star stretch and
/// a reduction: their layers read planes of stretched and reduced stars.
#[test]
fn stars_layers_are_drawn_from_stretched_and_reduced_planes() {
    use crate::derived::DerivedKind;
    let folder = tempfile::tempdir().unwrap();
    let names = [
        "red",
        "green",
        "blue",
        "red@stars",
        "green@stars",
        "blue@stars",
    ];
    let pixel = starless_and_stars(SIZE.0, SIZE.1, 3);
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &pixel);
    let mut document = bare(document(&names));
    let end = document.stage(StageKind::Stretch).steps.len();
    document
        .insert_step(StageKind::Stretch, end, rgb_star_stretch())
        .unwrap();
    let unreduced = render(&document, &store, &Place::Final);
    assert!(unreduced.not_drawn.is_empty(), "{:?}", unreduced.not_drawn);
    assert!(planes_wanted(&document, &store)
        .iter()
        .any(|kind| matches!(kind, DerivedKind::StretchedStars { .. })));
    let stars: Vec<_> = document
        .layers()
        .iter()
        .filter(|layer| layer.name.contains("stars"))
        .map(|layer| layer.id)
        .collect();
    assert_eq!(stars.len(), 3);
    for id in stars {
        document.layer_mut(id).unwrap().star_reduction = 0.8;
    }
    let reduced = render(&document, &store, &Place::Final);
    assert!(reduced.not_drawn.is_empty(), "{:?}", reduced.not_drawn);
    // A reduced star holds less light, and the sky away from the stars
    // is as it was.
    assert!(
        star_light(&reduced) < star_light(&unreduced) - 0.5,
        "{} and {}",
        star_light(&reduced),
        star_light(&unreduced)
    );
    assert!(
        close(at(&reduced, 500, 500), at(&unreduced, 500, 500), 0.02),
        "{:?} and {:?}",
        at(&reduced, 500, 500),
        at(&unreduced, 500, 500)
    );
}

/// In an HDR picture the Star stretch's Headroom amount takes the stars
/// above SDR white, and a lower Headroom from takes more of each star
/// there. With no amount the stars end at white, as before.
#[test]
fn the_star_stretch_takes_stars_into_the_headroom() {
    use crate::studio_model::{STAR_HEADROOM_AMOUNT, STAR_HEADROOM_FROM};
    let folder = tempfile::tempdir().unwrap();
    let names = [
        "red",
        "green",
        "blue",
        "red@stars",
        "green@stars",
        "blue@stars",
    ];
    let pixel = starless_and_stars(SIZE.0, SIZE.1, 3);
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &pixel);
    let mut document = bare(document(&names));
    let end = document.stage(StageKind::Stretch).steps.len();
    document
        .insert_step(StageKind::Stretch, end, rgb_star_stretch())
        .unwrap();
    let step = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.kind.name() == flow_operations::STAR_STRETCH)
        .unwrap()
        .id;
    // Highlights not preserved, so the brightest star is at white and the
    // headroom's gain on it can be read.
    let mut settings = match &document.step(step).unwrap().1.kind {
        StepKind::Operation { settings, .. } => settings.clone(),
        StepKind::Heal { .. } => unreachable!(),
    };
    settings[crate::studio_model::STAR_PRESERVE_HIGHLIGHTS] = 0.0.into();
    assert!(document.set_step_settings(step, settings));
    // The red stars alone, each layer tinted as it is in the picture.
    let red_stars = document
        .layers()
        .iter()
        .find(|layer| layer.name.contains("R stars"))
        .unwrap()
        .id;
    for layer in document
        .layers()
        .iter()
        .map(|layer| layer.id)
        .collect::<Vec<_>>()
    {
        document.layer_mut(layer).unwrap().visible = layer == red_stars;
    }
    let set = |document: &mut Document, from: Option<f64>, amount: f64| {
        let mut settings = match &document.step(step).unwrap().1.kind {
            StepKind::Operation { settings, .. } => settings.clone(),
            StepKind::Heal { .. } => unreachable!(),
        };
        settings[STAR_HEADROOM_AMOUNT] = amount.into();
        if let Some(from) = from {
            settings[STAR_HEADROOM_FROM] = from.into();
        }
        assert!(document.set_step_settings(step, settings));
    };
    let sdr = render(&document, &store, &Place::Final);
    document.headroom = Some(2.0);
    // HDR alone leaves the stars where they were.
    let at_white = render(&document, &store, &Place::Final);
    assert!(at_white.not_drawn.is_empty(), "{:?}", at_white.not_drawn);
    set(&mut document, None, 1.0);
    let into_headroom = render(&document, &store, &Place::Final);
    set(&mut document, Some(0.4), 1.0);
    let from_lower = render(&document, &store, &Place::Final);
    let center = |rendered: &Rendered| at(rendered, 140, 180)[0];
    assert!(close(at(&sdr, 140, 180), at(&at_white, 140, 180), 1e-4));
    // The brightest star reaches the headroom's peak, two stops: on the
    // extended sRGB curve, 1.82 times its value at white.
    let gain = center(&into_headroom) / center(&at_white);
    assert!((gain - 1.8248).abs() < 0.02, "{gain}");
    // Each star's glow rises too, and more from a lower start.
    assert!(star_light(&into_headroom) > star_light(&at_white) * 1.2);
    assert!(
        star_light(&from_lower) > star_light(&into_headroom),
        "{} and {}",
        star_light(&from_lower),
        star_light(&into_headroom)
    );
}

/// In an SDR picture the Star stretch's Headroom amount gives a bright
/// star more color: its channels rise above white each by its own
/// brightness and come back under it scaled alike, so they end further
/// apart than the curve alone leaves them, and nothing is above white.
#[test]
fn the_star_stretchs_headroom_gives_stars_more_color_in_an_sdr_picture() {
    use crate::studio_model::STAR_HEADROOM_AMOUNT;
    let folder = tempfile::tempdir().unwrap();
    let names = [
        "red",
        "green",
        "blue",
        "red@stars",
        "green@stars",
        "blue@stars",
    ];
    let pixel = starless_and_stars(SIZE.0, SIZE.1, 3);
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &pixel);
    let mut document = bare(document(&names));
    let end = document.stage(StageKind::Stretch).steps.len();
    document
        .insert_step(StageKind::Stretch, end, rgb_star_stretch())
        .unwrap();
    let step = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.kind.name() == flow_operations::STAR_STRETCH)
        .unwrap()
        .id;
    // The stars alone.
    for layer in document
        .layers()
        .iter()
        .map(|layer| (layer.id, layer.name.contains("stars")))
        .collect::<Vec<_>>()
    {
        document.layer_mut(layer.0).unwrap().visible = layer.1;
    }
    assert!(document.headroom.is_none());
    let before = render(&document, &store, &Place::Final);
    let mut settings = match &document.step(step).unwrap().1.kind {
        StepKind::Operation { settings, .. } => settings.clone(),
        StepKind::Heal { .. } => unreachable!(),
    };
    settings[STAR_HEADROOM_AMOUNT] = 1.0.into();
    assert!(document.set_step_settings(step, settings));
    let after = render(&document, &store, &Place::Final);
    assert!(after.not_drawn.is_empty(), "{:?}", after.not_drawn);
    assert_eq!(after.peak, 1.0);
    let brightest = after.image.data.iter().copied().fold(f32::MIN, f32::max);
    assert!(brightest < 1.0, "{brightest}");
    // The star's core: red is the brightest channel and blue the faintest.
    let (was, now) = (at(&before, 140, 180), at(&after, 140, 180));
    assert!(was[0] > was[2] && now[0] > now[2], "{was:?} and {now:?}");
    assert!(
        now[2] / now[0] < was[2] / was[0] - 0.05,
        "{was:?} and {now:?}"
    );
    // The sky between the stars, under Headroom from, is as it was.
    assert!(close(at(&before, 10, 10), at(&after, 10, 10), 1e-5));
}

/// Stars a tool took out of H-alpha, reduced with no star stretch: a plane
/// of reduced stars.
#[test]
fn a_narrowband_stars_layer_is_reduced() {
    use crate::derived::DerivedKind;
    use crate::studio_model::LayerSource;
    let folder = tempfile::tempdir().unwrap();
    let names = ["ha", "oiii", "ha@stars"];
    let pixel = starless_and_stars(SIZE.0, SIZE.1, 2);
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &pixel);
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    let stars = document
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, LayerSource::Band { band } if band == "ha@stars"))
        .map(|layer| layer.id)
        .expect("a stars layer");
    let unreduced = render(&document, &store, &Place::Final);
    document.layer_mut(stars).unwrap().star_reduction = 0.8;
    assert!(planes_wanted(&document, &store)
        .iter()
        .any(|kind| matches!(kind, DerivedKind::ReducedStars { .. })));
    let reduced = render(&document, &store, &Place::Final);
    assert!(reduced.not_drawn.is_empty(), "{:?}", reduced.not_drawn);
    assert!(
        star_light(&reduced) < star_light(&unreduced) - 0.5,
        "{} and {}",
        star_light(&reduced),
        star_light(&unreduced)
    );
}

/// A layer of one input's stars with a Catalog color asks for the catalog's
/// colors as three planes of the whole image. A store with no plate solve
/// has none to give, and the picture is drawn without them.
#[test]
fn a_stars_layer_with_a_catalog_color_asks_for_its_three_planes() {
    use crate::derived::DerivedKind;
    use crate::studio_model::{LayerSource, StarCatalogChange};
    let folder = tempfile::tempdir().unwrap();
    let names = ["ha", "oiii", "ha@stars"];
    let pixel = starless_and_stars(SIZE.0, SIZE.1, 2);
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &pixel);
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    assert!(!planes_wanted(&document, &store)
        .iter()
        .any(|kind| matches!(kind, DerivedKind::StarTint { .. })));
    let stars = document
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, LayerSource::Band { band } if band == "ha@stars"))
        .map(|layer| layer.id)
        .expect("a stars layer");
    let plain = render(&document, &store, &Place::Final);
    document.layer_mut(stars).unwrap().star_catalog_color = 1.25;
    let channels_of = |document: &Document, wanted: StarCatalogChange| {
        let mut channels: Vec<u8> = planes_wanted(document, &store)
            .into_iter()
            .filter_map(|kind| match kind {
                DerivedKind::StarTint {
                    channel,
                    amount_milli: 1250,
                    change,
                } if change == wanted => Some(channel),
                _ => None,
            })
            .collect();
        channels.sort_unstable();
        channels
    };
    assert_eq!(channels_of(&document, StarCatalogChange::Hue), [0, 1, 2]);
    // A layer whose color changes the brightness too asks for its own.
    let mut darker = document.clone();
    darker.layer_mut(stars).unwrap().star_catalog_change = StarCatalogChange::HueAndBrightness;
    assert_eq!(
        channels_of(&darker, StarCatalogChange::HueAndBrightness),
        [0, 1, 2]
    );
    assert!(channels_of(&darker, StarCatalogChange::Hue).is_empty());
    // A layer that is not of stars asks for none.
    let mut other = bare(crate::render_tests::document(&names));
    stretch_inputs_with(&mut other, "asinh");
    let nebula = other
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, LayerSource::Band { band } if band == "ha"))
        .map(|layer| layer.id)
        .expect("a starless layer");
    other.layer_mut(nebula).unwrap().star_catalog_color = 1.0;
    assert!(!planes_wanted(&other, &store)
        .iter()
        .any(|kind| matches!(kind, DerivedKind::StarTint { .. })));
    // The store has no plate solve: the stars are drawn as they were.
    let rendered = render(&document, &store, &Place::Final);
    assert_eq!(rendered.image.data, plain.image.data);
    assert!(
        rendered
            .not_drawn
            .iter()
            .any(|reason| reason.contains("catalog color")),
        "{:?}",
        rendered.not_drawn
    );
}

/// An Output stretch on the picture is resolved from every pixel of the
/// picture beneath it, as Seiza resolves it from that picture.
#[test]
fn an_output_stretch_is_resolved_from_the_whole_picture() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "asinh");
    let beneath = render(&document, &store, &Place::Final);
    let step = automatic_output_stretch();
    let config = crate::output_stretch::config_of(match &step.kind {
        StepKind::Operation { settings, .. } => settings,
        StepKind::Heal { .. } => unreachable!(),
    })
    .unwrap();
    document.add_picture_step(step);
    let rendered = render(&document, &store, &Place::Final);
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    let plan = config.resolve_for(&beneath.image.data, 3).unwrap();
    let expected = plan.apply_f32(&beneath.image.data, 3).unwrap();
    let mut differs = false;
    // The star is clipped at white in `beneath`, so it is left out.
    for (x, y) in &PLACES[..3] {
        let (x, y) = (*x, *y);
        let from = (y * SIZE.0 + x) * 3;
        let wanted = [expected[from], expected[from + 1], expected[from + 2]];
        assert!(
            close(at(&rendered, x, y), wanted, 1e-5),
            "{x},{y}: {:?} and {wanted:?}",
            at(&rendered, x, y)
        );
        differs |= !close(at(&rendered, x, y), at(&beneath, x, y), 1e-3);
    }
    assert!(differs, "the stretch changed nothing");
}

/// Texture leaves the picture's noise alone: Seiza's measure of the noise
/// of the whole picture beneath the Tone step.
#[test]
fn texture_measures_the_noise_of_the_whole_picture() {
    use seiza_compose::picture::{FinishKind, FinishStep};
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let beneath = render(&document, &store, &Place::Final);
    let mut settings = crate::tone_step::new_settings();
    settings["texture"] = json!(0.8);
    document.add_picture_step(picture_step(crate::tone_step::OPERATION, settings.clone()));
    let rendered = render(&document, &store, &Place::Final);
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    let noise = seiza_compose::tone::luminance_noise(
        &beneath.image.data,
        SIZE.0,
        SIZE.1,
        crate::canvas::WORKING_SPACE,
    );
    assert!(noise > 0.0);
    let mut tone = crate::tone_step::from_settings(&settings);
    tone.noise = noise;
    let expected = crate::canvas::finished_image(
        &[FinishStep {
            kind: FinishKind::Tone(tone),
            opacity: 1.0,
            mask: None,
            range: None,
        }],
        0.0,
        &beneath.image.data,
        SIZE.0,
        SIZE.1,
    );
    let mut differs = false;
    // The star is clipped at white in `beneath`, so it is left out.
    for (x, y) in &PLACES[..3] {
        let (x, y) = (*x, *y);
        let from = (y * SIZE.0 + x) * 3;
        let wanted = [expected[from], expected[from + 1], expected[from + 2]].map(|v| v.min(1.0));
        assert!(
            close(at(&rendered, x, y), wanted, 1e-5),
            "{x},{y}: {:?} and {wanted:?}",
            at(&rendered, x, y)
        );
        differs |= !close(at(&rendered, x, y), at(&beneath, x, y), 1e-4);
    }
    assert!(differs, "Texture changed nothing");
    // With another measure of the noise the picture differs: the noise is
    // read.
    tone.noise = noise * 4.0;
    let other = crate::canvas::finished_image(
        &[FinishStep {
            kind: FinishKind::Tone(tone),
            opacity: 1.0,
            mask: None,
            range: None,
        }],
        0.0,
        &beneath.image.data,
        SIZE.0,
        SIZE.1,
    );
    assert!(other
        .iter()
        .zip(&expected)
        .any(|(a, b)| (a - b).abs() > 1e-3));
}

/// The narrowband balance matches OIII to H-alpha, from the whole of both
/// bands at a quarter of the resolution.
#[test]
fn a_narrowband_balance_is_resolved_and_drawn() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let unbalanced = render(&document, &store, &Place::Final);
    let step = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.kind.name() == flow_operations::NARROWBAND)
        .map(|step| step.id);
    let step = step.unwrap_or_else(|| {
        let step = crate::scene::operation(flow_operations::NARROWBAND, Accepts::Either);
        let id = step.id;
        document.insert_step(StageKind::Stretch, 0, step).unwrap();
        id
    });
    let mut balance = crate::studio_model::starting_balance();
    balance["oiii_boost"] = json!(2.0);
    document.set_step_settings(step, json!({ "balance": balance }));
    let rendered = render(&document, &store, &Place::Final);
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    // On the nebula's side OIII, which the palette shows in green and
    // blue, is lifted; H-alpha, the reference, is as it was.
    let (before, after) = (at(&unbalanced, 300, 250), at(&rendered, 300, 250));
    assert!(after[2] > before[2] + 0.02, "{before:?} {after:?}");
    for ((x, y), expected) in PLACES.into_iter().zip(BALANCED) {
        assert!(
            close(at(&rendered, x, y), expected, 2e-3),
            "{x},{y}: {:?}",
            at(&rendered, x, y)
        );
    }
}

/// [`a_narrowband_balance_is_resolved_and_drawn`]'s picture at [`PLACES`].
const BALANCED: [[f32; 3]; 4] = [
    [0.08222378, 0.035274938, 0.03527494],
    [0.7771326, 0.94850886, 0.9485089],
    [0.7716949, 0.5962187, 0.59621876],
    [0.97187203, 0.9932888, 0.9932889],
];

/// A layer's painted mask and a heal of the picture, both already in the
/// document, are drawn.
#[test]
fn a_painted_mask_and_a_heal_in_the_document_are_drawn() {
    use crate::studio_model::{LayerSource, Stroke, StrokeMode};
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let plain = render(&document, &store, &Place::Final);
    let oiii = document
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, LayerSource::Band { band } if band == "oiii"))
        .map(|layer| layer.id)
        .unwrap();
    let mut hidden = document.clone();
    hidden.layer_mut(oiii).unwrap().visible = false;
    let without = render(&hidden, &store, &Place::Final);
    // OIII shows only inside a hard dab on the nebula.
    document
        .paint_layer_mask(
            oiii,
            Stroke {
                points: vec![[350.0, 300.0]],
                radius: 60.0,
                hardness: 1.0,
                mode: StrokeMode::Add,
                opacity: None,
            },
        )
        .unwrap();
    let masked = render(&document, &store, &Place::Final);
    assert!(masked.not_drawn.is_empty(), "{:?}", masked.not_drawn);
    assert!(close(at(&masked, 350, 300), at(&plain, 350, 300), 1e-5));
    assert!(close(at(&masked, 10, 10), at(&without, 10, 10), 1e-5));
    assert!(!close(at(&plain, 10, 10), at(&without, 10, 10), 1e-3));
    // A heal of the picture copies from 60 pixels to the right.
    document.add_picture_step(StepRecord::new(StepKind::Heal {
        stroke: Stroke {
            points: vec![[141.0, 181.0]],
            radius: 12.0,
            hardness: 1.0,
            mode: StrokeMode::Add,
            opacity: None,
        },
        offset: [60, 0],
        shift: vec![0.0; 3],
        matched: None,
    }));
    let healed = render(&document, &store, &Place::Final);
    assert!(healed.not_drawn.is_empty(), "{:?}", healed.not_drawn);
    assert!(
        close(at(&healed, 141, 181), at(&masked, 201, 181), 1e-5),
        "{:?} and {:?}",
        at(&healed, 141, 181),
        at(&masked, 201, 181)
    );
    assert!(!close(at(&masked, 141, 181), at(&masked, 201, 181), 1e-2));
    assert!(close(at(&healed, 300, 250), at(&masked, 300, 250), 1e-6));
}

/// Writes a flat picture of `color` as a 16-bit TIFF into `folder` under
/// the name a layer's file is kept by, and returns the layer's record.
pub(crate) fn layer_file(
    folder: &Path,
    size: (usize, usize),
    color: [f32; 3],
) -> crate::studio_model::LayerFile {
    use crate::studio_model::{FileStamp, LayerFile};
    let file = LayerFile {
        name: "Retouched.tif".to_string(),
        stamp: FileStamp {
            bytes: 1,
            modified_nanos: 1,
            sha256: "ab".repeat(32),
        },
        follows: None,
        origin: None,
    };
    let rgb: Vec<f32> = (0..size.0 * size.1).flat_map(|_| color).collect();
    std::fs::create_dir_all(folder).unwrap();
    crate::export::save(
        &folder.join(file.stored_name()),
        size.0,
        size.1,
        &rgb,
        None,
        &[],
    )
    .unwrap();
    file
}

/// A layer that shows a file is read through [`crate::render::LayerFiles`],
/// and a layer whose file is not there is listed as not drawn.
#[test]
fn a_file_layer_is_read_from_the_pictures_files() {
    use crate::render::FilesFolder;
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let color = [0.25, 0.5, 0.75];
    let files = folder.path().join("picture.files");
    document.add_file_layer("Retouched", layer_file(&files, SIZE, color));
    let draw = |files: &dyn crate::render::LayerFiles| {
        render_document(
            &document,
            &store,
            files,
            &ResultsBeside(store.clone()),
            &Place::Final,
            &RenderDocument::default(),
        )
        .unwrap()
    };
    // On top of every layer, the file is the picture.
    let rendered = draw(&FilesFolder(files));
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    for (x, y) in PLACES {
        assert!(
            close(at(&rendered, x, y), color, 2.0 / 65535.0),
            "{x},{y}: {:?}",
            at(&rendered, x, y)
        );
    }
    // Without its file the layer is named, and the layers beneath show.
    let missing = draw(&NoFiles);
    assert_eq!(missing.not_drawn, ["Retouched (Retouched.tif)"]);
    assert!(!close(at(&missing, 350, 300), color, 1e-2));
}

/// An HDR picture keeps what is above SDR white, up to its peak.
#[test]
fn an_hdr_picture_keeps_its_headroom() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    let sdr = render(&document, &store, &Place::Final);
    document.headroom = Some(2.0);
    let hdr = render(&document, &store, &Place::Final);
    assert!(hdr.not_drawn.is_empty(), "{:?}", hdr.not_drawn);
    assert_eq!(sdr.peak, 1.0);
    let peak = seiza_compose::tone::extended_srgb_encode(4.0);
    assert!((hdr.peak - peak).abs() < 1e-6, "{}", hdr.peak);
    let brightest =
        |rendered: &Rendered| rendered.image.data.iter().copied().fold(f32::MIN, f32::max);
    assert!(brightest(&sdr) <= 1.0);
    assert!(brightest(&hdr) > 1.2 && brightest(&hdr) <= hdr.peak);
    // The sky and the nebula, below the knee, are as the SDR picture's.
    assert!(close(at(&hdr, 10, 10), at(&sdr, 10, 10), 1e-5));
}

/// A white balance takes star cores past white. Clipped, the picture's
/// default, each channel of a core stops at white; with the roll-off no
/// value reaches white, and a core keeps one channel above the others.
#[test]
fn values_above_white_are_clipped_or_rolled_off_as_the_picture_says() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    document.add_picture_step(picture_step("White balance", json!({ "temperature": 1.0 })));
    assert_eq!(document.roll_off, None);
    let clipped = render(&document, &store, &Place::Final);
    document.set_roll_off(Some(0.8));
    let rolled = render(&document, &store, &Place::Final);
    assert!(rolled.not_drawn.is_empty(), "{:?}", rolled.not_drawn);
    assert_eq!(rolled.peak, 1.0);

    let at_white = |rendered: &Rendered| {
        rendered
            .image
            .data
            .iter()
            .filter(|value| **value >= 1.0)
            .count()
    };
    assert!(at_white(&clipped) > 20, "{}", at_white(&clipped));
    assert_eq!(at_white(&rolled), 0);
    // The brightest pixel, a star's core: red at white when clipped, and
    // under it, in the same order as the other two, when rolled off.
    let pixels = clipped.image.data.len() / 3;
    let core = (0..pixels)
        .max_by(|a, b| {
            let sum = |at: usize| -> f32 { rolled.image.data[at * 3..at * 3 + 3].iter().sum() };
            sum(*a).total_cmp(&sum(*b))
        })
        .unwrap();
    let (x, y) = (core % clipped.image.width, core / clipped.image.width);
    let (was, now) = (at(&clipped, x, y), at(&rolled, x, y));
    assert_eq!(was[0], 1.0, "{was:?}");
    assert!(
        now[0] > 0.9 && now[0] < 1.0 && now[0] > now[1] && now[1] > now[2],
        "{now:?}"
    );
    // The sky, under the knee, is not changed.
    assert_eq!(at(&clipped, 10, 10), at(&rolled, 10, 10));
    // A view of one input is not the finished picture and has no roll-off.
    let input = Place::InputResult("red".to_string());
    let of_input = render(&document, &store, &input);
    document.set_roll_off(None);
    assert_eq!(bytes(&of_input), bytes(&render(&document, &store, &input)));
}

/// A Pixel math step on the picture: as it is made it changes nothing, it
/// swaps the picture's channels when written to, and it reads inputs by
/// name beside the picture beneath.
#[test]
fn a_pixel_math_step_is_drawn_from_the_picture_beneath_and_from_inputs() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "asinh");
    let before = render(&document, &store, &Place::Final);
    let step = picture_step("Pixel math", json!({}));
    let id = step.id;
    document.add_picture_step(step);
    let unchanged = render(&document, &store, &Place::Final);
    assert!(unchanged.not_drawn.is_empty(), "{:?}", unchanged.not_drawn);
    assert_eq!(bytes(&unchanged), bytes(&before));

    // One expression for all three, of the channel it is worked out for.
    document
        .set_pixel_math(id, "rgb", "$T * 0.5 + 0.25 * g")
        .unwrap();
    let halved = render(&document, &store, &Place::Final);
    let (was, now) = (at(&before, 350, 300), at(&halved, 350, 300));
    for channel in 0..3 {
        let expected = was[channel] * 0.5 + 0.25 * was[1];
        assert!(
            (now[channel] - expected).abs() < 1e-6,
            "{was:?} and {now:?}"
        );
    }
    // An expression for each channel; the one for all three is kept.
    document.set_pixel_math_split(id, true).unwrap();
    assert_eq!(
        bytes(&render(&document, &store, &Place::Final)),
        bytes(&before)
    );
    document.set_pixel_math(id, "red", "b").unwrap();
    document.set_pixel_math(id, "blue", "r * 0.5").unwrap();
    let swapped = render(&document, &store, &Place::Final);
    let (was, now) = (at(&before, 350, 300), at(&swapped, 350, 300));
    assert_eq!([now[0], now[1]], [was[2], was[1]]);
    assert!((now[2] - was[0] * 0.5).abs() < 1e-6, "{was:?} and {now:?}");

    // The inputs by name: each channel from an input as it is stretched,
    // which the picture beneath does not hold apart.
    document.set_pixel_math(id, "red", "Ha").unwrap();
    document
        .set_pixel_math(id, "green", "m = OIII ^ ~OIII; m * Ha + ~m * g")
        .unwrap();
    document.set_pixel_math(id, "blue", "OIII").unwrap();
    let mixed = render(&document, &store, &Place::Final);
    assert!(mixed.not_drawn.is_empty(), "{:?}", mixed.not_drawn);
    let now = at(&mixed, 350, 300);
    assert!(
        now.iter().all(|value| *value > 0.0 && *value <= 1.0),
        "{now:?}"
    );
    assert_ne!(bytes(&mixed), bytes(&before));
    // Red is H-alpha alone and blue OIII alone, so a picture of each input
    // in gray has them.
    let ha = at(
        &render(&document, &store, &Place::InputResult("ha".to_string())),
        350,
        300,
    );
    let oiii = at(
        &render(&document, &store, &Place::InputResult("oiii".to_string())),
        350,
        300,
    );
    assert!(
        (now[0] - ha[0]).abs() < 1e-5 && (now[2] - oiii[0]).abs() < 1e-5,
        "{now:?}, {ha:?}, {oiii:?}"
    );

    let refused = document.set_pixel_math(id, "red", "nii + r").unwrap_err();
    assert!(
        refused.starts_with("There is no input `nii`. Enter r, g or b"),
        "{refused}"
    );
    assert!(document.set_pixel_math(id, "alpha", "r").is_err());
    // Back to the one expression, as it was written.
    document.set_pixel_math_split(id, false).unwrap();
    assert_eq!(
        bytes(&render(&document, &store, &Place::Final)),
        bytes(&halved)
    );
}

/// The Exposure and Saturation templates draw what the adjustments of
/// those names draw, at the same amounts.
#[test]
fn the_exposure_and_saturation_templates_match_the_adjustments() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let base = {
        let mut document = bare(document(&NARROWBAND));
        stretch_inputs_with(&mut document, "asinh");
        document
    };
    let adjusted = |operation: &str, amount: f64| {
        let mut document = base.clone();
        document.add_picture_step(picture_step(operation, json!({ "amount": amount })));
        render(&document, &store, &Place::Final)
    };
    let written = |template: &str| {
        let mut document = base.clone();
        let step = picture_step("Pixel math", json!({}));
        let id = step.id;
        document.add_picture_step(step);
        document.use_pixel_math_template(id, template).unwrap();
        render(&document, &store, &Place::Final)
    };
    for (operation, amount) in [("Exposure", 0.5), ("Saturation", 1.4)] {
        let (adjustment, template) = (adjusted(operation, amount), written(operation));
        assert!(template.not_drawn.is_empty(), "{:?}", template.not_drawn);
        assert_ne!(
            bytes(&adjustment),
            bytes(&render(&base, &store, &Place::Final))
        );
        let widest = adjustment
            .image
            .data
            .iter()
            .zip(&template.image.data)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(widest < 1e-5, "{operation}: {widest}");
    }
}

/// A Pixel math step whose result leaves the picture's range: as computed
/// it is cut at white when the picture ends, and rescaled it is brought
/// into the range in proportion, from its lowest and highest value over
/// the whole picture, whatever part is rendered.
#[test]
fn a_pixel_math_result_outside_the_range_is_rescaled_when_asked() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "asinh");
    let step = picture_step("Pixel math", json!({}));
    let id = step.id;
    document.add_picture_step(step);
    document.set_pixel_math(id, "rgb", "t * 4 - 0.5").unwrap();
    let cut = render(&document, &store, &Place::Final);
    let at_white = |rendered: &Rendered| {
        rendered
            .image
            .data
            .iter()
            .filter(|value| **value >= 1.0)
            .count()
    };
    assert!(at_white(&cut) > 1000, "{}", at_white(&cut));

    document.set_pixel_math_rescale(id, true).unwrap();
    let rescaled = render(&document, &store, &Place::Final);
    assert!(rescaled.not_drawn.is_empty(), "{:?}", rescaled.not_drawn);
    let values = || rescaled.image.data.iter().copied();
    let (low, high) = (
        values().fold(f32::INFINITY, f32::min),
        values().fold(f32::NEG_INFINITY, f32::max),
    );
    // The whole range is used, and only the brightest pixel is at white.
    assert!(
        low.abs() < 1e-4 && (high - 1.0).abs() < 1e-4,
        "{low} to {high}"
    );
    assert!(at_white(&rescaled) < 10, "{}", at_white(&rescaled));
    // In proportion: two pixels keep the ratio of their differences from
    // a third as the expression gave them.
    let before = render(
        &{
            let mut plain = document.clone();
            plain.set_pixel_math(id, "rgb", "t").unwrap();
            plain
        },
        &store,
        &Place::Final,
    );
    let raw = |x: usize, y: usize| at(&before, x, y)[0] * 4.0 - 0.5;
    let now = |x: usize, y: usize| at(&rescaled, x, y)[0];
    let expected = (raw(190, 140) - raw(20, 20)) / (raw(150, 110) - raw(20, 20));
    let found = (now(190, 140) - now(20, 20)) / (now(150, 110) - now(20, 20));
    assert!((expected - found).abs() < 1e-3, "{expected} and {found}");
    // A result within the range is left as computed.
    document.set_pixel_math(id, "rgb", "t * 0.5 + 0.1").unwrap();
    let within = render(&document, &store, &Place::Final);
    document.set_pixel_math_rescale(id, false).unwrap();
    assert_eq!(
        bytes(&within),
        bytes(&render(&document, &store, &Place::Final))
    );
}

/// A layer behind a mask written as pixel math: the expression of the
/// built-in mask draws the same picture, and another expression, with a
/// named value and a comparison, is drawn too.
#[test]
fn a_mask_written_as_pixel_math_is_drawn() {
    use crate::studio_model::{MaskRecord, SharedMask};
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "asinh");
    let unmasked = render(&document, &store, &Place::Final);
    let mask = document.add_mask(SharedMask::new(vec!["ha".to_string(), "oiii".to_string()]));
    let layer = document.layers()[0].id;
    document.layer_mut(layer).unwrap().mask = Some(MaskRecord::Shared {
        mask,
        inverted: false,
    });
    let built_in = render(&document, &store, &Place::Final);
    assert!(built_in.not_drawn.is_empty(), "{:?}", built_in.not_drawn);
    assert_ne!(bytes(&built_in), bytes(&unmasked));

    let source = document.mask(mask).unwrap().pixel_math();
    document.set_mask_expression(mask, &source).unwrap();
    let written = render(&document, &store, &Place::Final);
    assert!(written.not_drawn.is_empty(), "{:?}", written.not_drawn);
    let widest = built_in
        .image
        .data
        .iter()
        .zip(&written.image.data)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(widest < 1e-5, "{widest}");

    document
        .set_mask_expression(mask, "m = max(Ha, OIII); iif(m > 0.4, 1, m / 0.4)")
        .unwrap();
    let other = render(&document, &store, &Place::Final);
    assert!(other.not_drawn.is_empty(), "{:?}", other.not_drawn);
    assert_ne!(bytes(&other), bytes(&written));
    assert_ne!(bytes(&other), bytes(&unmasked));
}

/// A mask of three chosen inputs and no pixel math is drawn as their
/// product, the same as the pixel math the inspector shows for it.
#[test]
fn a_mask_of_three_chosen_inputs_is_drawn() {
    use crate::studio_model::{MaskRecord, MaskShape, SharedMask};
    let folder = tempfile::tempdir().unwrap();
    const SHO: [&str; 3] = ["ha", "oiii", "sii"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &SHO, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&SHO));
    stretch_inputs_with(&mut document, "asinh");
    let two = SharedMask::new(vec!["ha".to_string(), "oiii".to_string()]);
    let three = SharedMask::new(vec![
        "ha".to_string(),
        "oiii".to_string(),
        "sii".to_string(),
    ]);
    let mask = document.add_mask(two);
    let layer = document.layers()[0].id;
    document.layer_mut(layer).unwrap().mask = Some(MaskRecord::Shared {
        mask,
        inverted: false,
    });
    let of_two = render(&document, &store, &Place::Final);
    for shape in [MaskShape::PowerOfInverse, MaskShape::Value] {
        let chosen = document.mask_mut(mask).unwrap();
        chosen.inputs = three.inputs.clone();
        chosen.expression = None;
        chosen.shape = shape;
        let of_three = render(&document, &store, &Place::Final);
        assert!(of_three.not_drawn.is_empty(), "{:?}", of_three.not_drawn);
        assert_ne!(bytes(&of_three), bytes(&of_two));
        let source = document.mask(mask).unwrap().pixel_math();
        document.set_mask_expression(mask, &source).unwrap();
        let written = render(&document, &store, &Place::Final);
        assert_eq!(bytes(&of_three), bytes(&written), "{source}");
    }
}

/// A mask by color and a mask that is grown or shrunk are drawn. A layer
/// behind a mask that is grown shows in more of the picture than behind
/// the mask as computed, and behind one that is shrunk in less.
#[test]
fn a_mask_by_color_and_a_grown_mask_are_drawn() {
    use crate::studio_model::{MaskRecord, SharedMask};
    let folder = tempfile::tempdir().unwrap();
    const SHO: [&str; 3] = ["ha", "oiii", "sii"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &SHO, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&SHO));
    stretch_inputs_with(&mut document, "asinh");
    let unmasked = render(&document, &store, &Place::Final);
    let mask = document.add_mask(SharedMask::new(vec!["ha".to_string()]));
    let layer = document.layers()[0].id;
    document.layer_mut(layer).unwrap().mask = Some(MaskRecord::Shared {
        mask,
        inverted: false,
    });

    // By color: every hue the inputs make, of any saturation, is the
    // whole picture; a narrow range of hue is part of it.
    let range = document.starting_color_range().unwrap();
    assert_eq!(range.inputs, ["sii", "ha", "oiii"].map(str::to_string));
    let mut drawn = Vec::new();
    for (hue, width) in [(0.0, 60.0), (120.0, 90.0), (240.0, 60.0)] {
        let range = crate::studio_model::ColorRange {
            hue,
            width,
            saturation: [0.0, 1.0],
            brightness: [0.0, 1.0],
            ..range.clone()
        };
        document.set_mask_color(mask, range).unwrap();
        let by_color = render(&document, &store, &Place::Final);
        assert!(by_color.not_drawn.is_empty(), "{:?}", by_color.not_drawn);
        assert_ne!(bytes(&by_color), bytes(&unmasked), "{hue}");
        drawn.push(bytes(&by_color));
    }
    // The three ranges select different pixels.
    assert!(drawn[0] != drawn[1] && drawn[1] != drawn[2] && drawn[0] != drawn[2]);

    // Grown and shrunk: a mask with a hard edge, not smoothed.
    document.set_mask_expression(mask, "Ha > 0.5").unwrap();
    document.mask_mut(mask).unwrap().smoothing = 0.0;
    let light = |document: &Document| -> f64 {
        let picture = render(document, &store, &Place::Final);
        assert!(picture.not_drawn.is_empty(), "{:?}", picture.not_drawn);
        picture
            .image
            .data
            .iter()
            .filter(|value| value.is_finite())
            .map(|value| f64::from(*value))
            .sum()
    };
    let as_computed = light(&document);
    document.mask_mut(mask).unwrap().grow = 6.0;
    let grown = light(&document);
    document.mask_mut(mask).unwrap().grow = -6.0;
    let shrunk = light(&document);
    assert!(
        shrunk < as_computed && as_computed < grown,
        "{shrunk} {as_computed} {grown}"
    );
    // Grown a little, then smoothed, is drawn too, and is neither the
    // mask grown alone nor the mask smoothed alone. Grown by 6 pixels,
    // this mask of noise covers the whole picture.
    let mut totals = Vec::new();
    for (grow, smoothing) in [(1.0, 0.0), (0.0, 3.0), (1.0, 3.0)] {
        let record = document.mask_mut(mask).unwrap();
        record.grow = grow;
        record.smoothing = smoothing;
        totals.push(light(&document));
    }
    assert!(
        totals[2] != totals[0] && totals[2] != totals[1] && totals[2] > as_computed,
        "{totals:?}"
    );
}

/// A mask of a catalog object is drawn: a layer behind it shows over the
/// object and nowhere else, and a touch-up takes part of it away.
#[test]
fn a_mask_of_a_catalog_object_is_drawn() {
    use crate::studio_model::{MaskRecord, SharedMask, Stroke, StrokeMode};
    let folder = tempfile::tempdir().unwrap();
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &["ha"], &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&["ha"]));
    stretch_inputs_with(&mut document, "asinh");
    let object = psf_studio_core::sky_objects::SkyObject {
        id: "a".into(),
        name: "A 1".into(),
        common_name: String::new(),
        kind: "galaxy".into(),
        center: [SIZE.0 as f32 / 2.0, SIZE.1 as f32 / 2.0],
        radii: [SIZE.0 as f32 / 4.0, SIZE.1 as f32 / 8.0],
        rotation: 0.0,
        outlines: Vec::new(),
        discs: Vec::new(),
    };
    let whole = render(&document, &store, &Place::Final);
    let mask = document.add_mask(SharedMask::of_object(&object));
    document
        .mask_mut(mask)
        .unwrap()
        .objects
        .as_mut()
        .unwrap()
        .softness = 0.0;
    let layer = document.layers()[0].id;
    document.layer_mut(layer).unwrap().mask = Some(MaskRecord::Shared {
        mask,
        inverted: false,
    });
    // Compares the whole picture with one behind the mask: which pixels
    // are the same, inside the object and outside it.
    let check = |document: &Document, erased: bool| {
        let masked = render(document, &store, &Place::Final);
        assert!(masked.not_drawn.is_empty(), "{:?}", masked.not_drawn);
        let channels = whole.image.channels;
        let at = |picture: &Rendered, x: usize, y: usize| {
            picture.image.data[(y * SIZE.0 + x) * channels]
        };
        let (cx, cy) = (SIZE.0 / 2, SIZE.1 / 2);
        let center = at(&masked, cx, cy);
        if erased {
            assert!(center < at(&whole, cx, cy));
        } else {
            assert_eq!(center, at(&whole, cx, cy));
        }
        // Along the long axis, inside; along the short one, outside.
        assert_eq!(
            at(&masked, cx + SIZE.0 / 6, cy),
            at(&whole, cx + SIZE.0 / 6, cy)
        );
        assert!(at(&masked, cx, cy + SIZE.1 / 6) < at(&whole, cx, cy + SIZE.1 / 6));
    };
    check(&document, false);
    document.mask_mut(mask).unwrap().touch_ups.push(Stroke {
        points: vec![object.center],
        radius: 3.0,
        hardness: 1.0,
        mode: StrokeMode::Subtract,
        opacity: None,
    });
    check(&document, true);
}

/// A mask and a Pixel math step each read six inputs, and one that names
/// nine is refused.
#[test]
fn a_mask_and_a_pixel_math_step_read_six_inputs() {
    use crate::studio_model::{MaskRecord, SharedMask};
    const SIX: [&str; 6] = ["ha", "oiii", "sii", "red", "green", "blue"];
    let folder = tempfile::tempdir().unwrap();
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &SIX, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&SIX));
    stretch_inputs_with(&mut document, "asinh");
    let plain = render(&document, &store, &Place::Final);
    let mask = document.add_mask(SharedMask::new(vec!["ha".to_string()]));
    let layer = document.layers()[0].id;
    document.layer_mut(layer).unwrap().mask = Some(MaskRecord::Shared {
        mask,
        inverted: false,
    });
    let of_one = render(&document, &store, &Place::Final);
    document
        .set_mask_expression(mask, "max(Ha, OIII, SII) * mean(red, green, blue)")
        .unwrap();
    assert_eq!(document.mask(mask).unwrap().inputs.len(), 6);
    let of_six = render(&document, &store, &Place::Final);
    assert!(of_six.not_drawn.is_empty(), "{:?}", of_six.not_drawn);
    assert_ne!(bytes(&of_six), bytes(&of_one));
    assert_ne!(bytes(&of_six), bytes(&plain));

    let step = picture_step("Pixel math", json!({}));
    let id = step.id;
    document.add_picture_step(step);
    document
        .set_pixel_math(
            id,
            "rgb",
            "t * 0.5 + 0.1 * mean(Ha, OIII, SII, red, green, blue)",
        )
        .unwrap();
    let stepped = render(&document, &store, &Place::Final);
    assert!(stepped.not_drawn.is_empty(), "{:?}", stepped.not_drawn);
    assert_ne!(bytes(&stepped), bytes(&of_six));

    let refused = document
        .set_mask_expression(mask, "a + b + c + d + e + f + g + h + i")
        .unwrap_err();
    assert!(refused.contains("no input"), "{refused}");
}

/// An upright crop is that part of the picture, and a crop turned by a
/// quarter turn is the same pixels turned.
#[test]
fn a_crop_is_cut_and_a_turned_crop_is_turned() {
    use crate::studio_model::{CropFrame, CropRecord};
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    document.crop = CropRecord::Whole;
    let whole = render(&document, &store, &Place::Final);
    let crop = |angle: f32| CropRecord::Region {
        x: 100,
        y: 80,
        width: 300,
        height: 200,
        angle,
    };
    document.crop = crop(0.0);
    let cut = render(&document, &store, &Place::Final);
    assert!(cut.not_drawn.is_empty(), "{:?}", cut.not_drawn);
    assert_eq!((cut.image.width, cut.image.height), (300, 200));
    for (x, y) in [(0, 0), (150, 100), (299, 199)] {
        assert_eq!(at(&cut, x, y), at(&whole, 100 + x, 80 + y));
    }
    // The whole frame, for a file an editor opens, whatever the crop.
    let frame = render_document(
        &document,
        &store,
        &NoFiles,
        &ResultsBeside(store.clone()),
        &Place::Final,
        &RenderDocument {
            region: crate::render::RenderRegion::Frame,
            ..RenderDocument::default()
        },
    )
    .unwrap();
    assert_eq!(bytes(&frame), bytes(&whole));
    document.crop = crop(90.0);
    let turned = render(&document, &store, &Place::Final);
    assert!(turned.not_drawn.is_empty(), "{:?}", turned.not_drawn);
    assert_eq!((turned.image.width, turned.image.height), (300, 200));
    let frame = CropFrame::of_record(document.crop, [0.0, 0.0, SIZE.0 as f64, SIZE.1 as f64]);
    assert_eq!(frame.angle, 90.0);
    for (x, y) in [(0, 0), (150, 100), (299, 199), (20, 180)] {
        // The middle of the turned picture's pixel, in the document.
        let offset = [x as f64 + 0.5 - 150.0, y as f64 + 0.5 - 100.0];
        let [from_x, from_y] = frame.in_document(offset);
        let (from_x, from_y) = (from_x.floor() as usize, from_y.floor() as usize);
        assert!(
            close(at(&turned, x, y), at(&whole, from_x, from_y), 1e-6),
            "{x},{y} from {from_x},{from_y}: {:?} and {:?}",
            at(&turned, x, y),
            at(&whole, from_x, from_y)
        );
    }
}

/// A document with everything a render resolves: layered stretches, an
/// output stretch on the picture, Texture, a balance and a turned crop.
fn full_document() -> Document {
    let mut document = bare(document(&NARROWBAND));
    document.add_picture_step(automatic_output_stretch());
    let mut settings = crate::tone_step::new_settings();
    settings["texture"] = json!(0.6);
    document.add_picture_step(picture_step(crate::tone_step::OPERATION, settings));
    document.crop = crate::studio_model::CropRecord::Region {
        x: 60,
        y: 50,
        width: 520,
        height: 440,
        angle: 7.0,
    };
    document.headroom = Some(1.0);
    document
}

/// The same store and document give the same bytes each time.
#[test]
fn a_render_gives_the_same_bytes_each_time() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let document = full_document();
    let first = render(&document, &store, &Place::Final);
    assert!(first.not_drawn.is_empty(), "{:?}", first.not_drawn);
    let second = render(&document, &store, &Place::Final);
    assert_eq!(bytes(&first), bytes(&second));
    assert_eq!(first.peak.to_bits(), second.peak.to_bits());
    // A document read back from its JSON is the same document.
    let reread = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(
        bytes(&render(&reread, &store, &Place::Final)),
        bytes(&first)
    );
}

/// The same store and document give the same bytes on one thread and on
/// several.
#[test]
fn a_render_gives_the_same_bytes_with_any_number_of_threads() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let document = full_document();
    let with_threads = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| bytes(&render(&document, &store, &Place::Final)))
    };
    let one = with_threads(1);
    assert_eq!(one, with_threads(2));
    assert_eq!(one, with_threads(7));
}

/// The change an export sees: an Output stretch is resolved from the whole
/// picture, where the canvas resolves it from 64 patches. On a picture
/// whose bright part lies between the patches, the patches hold only dark
/// sky, and a stretch resolved from them is wrong for the picture.
#[test]
fn an_output_stretch_sees_what_lies_between_the_canvas_patches() {
    let folder = tempfile::tempdir().unwrap();
    let (width, height) = (2048, 1400);
    let (patches, size) = crate::scene::picture_patches([0.0, 0.0, width as f32, height as f32]);
    let in_patch = |x: usize, y: usize| {
        patches.iter().any(|[left, top]| {
            (*left as usize..(*left + size) as usize).contains(&x)
                && (*top as usize..(*top + size) as usize).contains(&y)
        })
    };
    // Dark sky inside the patches and a bright field everywhere else:
    // more than half the picture.
    let pixel = move |channel: usize, x: usize, y: usize| {
        let level = if in_patch(x, y) { 300.0 } else { 3000.0 };
        level + 40.0 * noise(channel, x, y)
    };
    let store = write_store(folder.path(), width, height, &["ha"], &pixel);
    let mut document = bare(document(&["ha"]));
    stretch_inputs_with(&mut document, "linear");
    let beneath = render(&document, &store, &Place::Final);
    let step = automatic_output_stretch();
    let config = crate::output_stretch::config_of(match &step.kind {
        StepKind::Operation { settings, .. } => settings,
        StepKind::Heal { .. } => unreachable!(),
    })
    .unwrap();
    document.add_picture_step(step);
    let rendered = render(&document, &store, &Place::Final);
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    // What the canvas resolves: the same stretch from its 64 patches.
    let mut sampled = Vec::new();
    for [left, top] in &patches {
        for y in *top as usize..(*top + size) as usize {
            let from = (y * width + *left as usize) * 3;
            sampled.extend_from_slice(&beneath.image.data[from..from + size as usize * 3]);
        }
    }
    let from_patches = config.resolve_for(&sampled, 3).unwrap();
    let from_picture = config.resolve_for(&beneath.image.data, 3).unwrap();
    let difference =
        crate::output_stretch::plan_difference(&Ok(from_patches.clone()), &Ok(from_picture));
    assert!(difference > 0.2, "{difference}");
    // An automatic midtones stretch of linked channels takes the median
    // of the picture's samples, red, green and blue together, to its
    // target median. That median is a sample of the bright field. The
    // export's stretch takes it to the target; the patches' stretch, made
    // for dark sky, takes it to nearly white.
    let median = |values: &[f32]| {
        let mut sorted: Vec<f32> = values.to_vec();
        sorted.sort_by(f32::total_cmp);
        sorted[sorted.len() / 2]
    };
    let target = crate::scene::new_stretch("auto-mtf")["target_median"]
        .as_f64()
        .expect("a target median") as f32;
    let exact = median(&rendered.image.data);
    assert!((exact - target).abs() < 0.03, "{exact} and {target}");
    let wrong = median(&from_patches.apply_f32(&beneath.image.data, 3).unwrap());
    assert!(wrong > target + 0.4, "{wrong}");
}

/// An Output stretch with a layer above it is resolved from every pixel
/// of what is beneath it, not from the whole picture.
#[test]
fn an_output_stretch_beneath_a_layer_is_resolved_from_what_is_beneath_it() {
    use crate::studio_model::{adjustment_layer, LayerSource};
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "asinh");
    let top = document.layers().last().unwrap().clone();
    assert!(matches!(top.source, LayerSource::Band { .. }));
    // The bottom layer alone, which the stretch will read.
    let mut alone = document.clone();
    alone.layer_mut(top.id).unwrap().visible = false;
    let beneath = render(&alone, &store, &Place::Final);
    let step = automatic_output_stretch();
    let config = crate::output_stretch::config_of(match &step.kind {
        StepKind::Operation { settings, .. } => settings,
        StepKind::Heal { .. } => unreachable!(),
    })
    .unwrap();
    let at_top = document.layers().len() - 1;
    document
        .insert_layer(at_top, adjustment_layer(step))
        .unwrap();
    assert_eq!(crate::render::beneath_views(&document).len(), 1);
    // With the top layer hidden, the picture is the bottom layer stretched.
    let mut hidden = document.clone();
    hidden.layer_mut(top.id).unwrap().visible = false;
    let rendered = render(&hidden, &store, &Place::Final);
    assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
    let plan = config.resolve_for(&beneath.image.data, 3).unwrap();
    let expected = plan.apply_f32(&beneath.image.data, 3).unwrap();
    for (x, y) in &PLACES[..3] {
        let from = (y * SIZE.0 + x) * 3;
        let wanted = [expected[from], expected[from + 1], expected[from + 2]];
        assert!(
            close(at(&rendered, *x, *y), wanted, 1e-5),
            "{x},{y}: {:?} and {wanted:?}",
            at(&rendered, *x, *y)
        );
    }
    // With it shown, the stretch is still resolved and nothing is left
    // out.
    let shown = render(&document, &store, &Place::Final);
    assert!(shown.not_drawn.is_empty(), "{:?}", shown.not_drawn);
}

/// What the canvas resolves from its 64 patches is compared with what the
/// whole picture gives. On a picture whose bright part the patches miss
/// the difference is past the threshold, so the canvas takes the whole
/// picture's values; on an even sky it is within it, so the canvas keeps
/// its own.
#[test]
fn the_canvas_is_corrected_only_when_its_patches_differ_from_the_picture() {
    use crate::output_stretch::ResolvedChains;
    use crate::render::{resolve_difference, resolve_from_whole_picture, WholePicture};
    use crate::tiles::TileSource;
    let folder = tempfile::tempdir().unwrap();
    let (width, height) = (2048, 1400);
    let (patches, size) = crate::scene::picture_patches([0.0, 0.0, width as f32, height as f32]);
    let in_patch = |x: usize, y: usize| {
        patches.iter().any(|[left, top]| {
            (*left as usize..(*left + size) as usize).contains(&x)
                && (*top as usize..(*top + size) as usize).contains(&y)
        })
    };
    let uneven = move |channel: usize, x: usize, y: usize| {
        let level = if in_patch(x, y) { 300.0 } else { 900.0 };
        level + 40.0 * noise(channel, x, y)
    };
    let even = |channel: usize, x: usize, y: usize| 300.0 + 40.0 * noise(channel, x, y);
    let mut document = bare(document(&["ha"]));
    stretch_inputs_with(&mut document, "asinh");
    document.add_picture_step(automatic_output_stretch());
    let mut settings = crate::tone_step::new_settings();
    settings["texture"] = json!(0.5);
    document.add_picture_step(picture_step(crate::tone_step::OPERATION, settings));
    let difference = |pixel: &dyn Fn(usize, usize, usize) -> f32| {
        let store = write_store(folder.path(), width, height, &["ha"], pixel);
        let (tiles, bands) = crate::store_tiles::open_store(&store).unwrap();
        let tiles = std::sync::Arc::new(tiles);
        // The canvas is corrected once its bands are analysed from the
        // whole image, as a render's are.
        let bands = bands.with_whole_samples(&tiles.whole_samples(None, &|| false).unwrap());
        let pyramid = tiles.pyramid();
        let region = seiza_compose::ReferenceRegion {
            x: 0,
            y: 0,
            width: pyramid.width as usize,
            height: pyramid.height as usize,
        };
        let analysis = |states: &[crate::store_tiles::BandState]| {
            std::sync::Arc::new(bands.stretches(states).unwrap())
        };
        // The canvas's side: the picture beneath the steps at the patches,
        // and the scene built with them.
        let id = 7;
        let mut chains = ResolvedChains::default();
        let (mut sampled, states) =
            crate::scene::sampled_scene(&document, &bands, 0, &mut chains, &[]);
        sampled.stretches = analysis(&states);
        let samples = crate::sampling::sample_patches(
            &sampled.combined(&[]),
            &store,
            Vec::new(),
            &patches,
            size,
        )
        .unwrap();
        crate::scene::scene(
            &document,
            &bands,
            &Place::Final.view(),
            0,
            Some((id, &samples)),
            &mut chains,
            &[],
        );
        let fast = chains.resolved_from(id);
        assert_eq!((fast.chains.len(), fast.noise.len()), (1, 1));
        let exact = resolve_from_whole_picture(
            WholePicture {
                document: &document,
                bands: &bands,
                store: tiles,
                planes: &[],
                resolved: &Default::default(),
                places: &[Place::Final],
                region,
                id,
            },
            &analysis,
            &psf_studio_core::tools::host::CancelSignal::new(|| false),
        )
        .unwrap();
        assert_eq!((exact.chains.len(), exact.noise.len()), (1, 1));
        // Drawn with the whole picture's values, the scene has them.
        let mut corrected = ResolvedChains::default();
        corrected.exact = Some(std::sync::Arc::new(exact.clone()));
        crate::scene::scene(
            &document,
            &bands,
            &Place::Final.view(),
            0,
            Some((id, &samples)),
            &mut corrected,
            &[],
        );
        assert!(corrected.resolved_from(id).chains.is_empty());
        resolve_difference(&fast, &exact)
    };
    let missed = difference(&uneven);
    assert!(missed.needs_correction(), "{missed:?}");
    assert!(
        missed.stretch > 10.0 * crate::render::ResolveDifference::STRETCH_THRESHOLD,
        "{missed:?}"
    );
    let sky = difference(&even);
    assert!(!sky.needs_correction(), "{sky:?}");
}

/// A tool step of the picture that has not run is listed, and its result
/// is drawn once it is beside the store: under its identity, or under the
/// name PSF Studio gave results before the identity came from the store's
/// key.
#[test]
fn a_tools_result_is_read_and_a_tool_not_run_is_listed() {
    use crate::late_tools::{late_steps, result_path, seiza_stacking_image::Image, write_fits};
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let mut tool = crate::studio_model::tool_step(json!({ "provider": "nxt" }));
    tool.band = None;
    document.add_picture_step(tool);
    let listed = render(&document, &store, &Place::Final);
    assert_eq!(listed.not_drawn.len(), 1, "{:?}", listed.not_drawn);
    assert!(listed.not_drawn[0].ends_with(crate::scene::NOT_RUN));
    let step = late_steps(&document, &store).pop().unwrap();
    assert_ne!(step.identity, step.earlier_identity);
    let color = [0.2_f32, 0.4, 0.6];
    let image = Image {
        width: SIZE.0,
        height: SIZE.1,
        channels: 3,
        data: (0..SIZE.0 * SIZE.1).flat_map(|_| color).collect(),
    };
    std::fs::create_dir_all(crate::late_tools::folder(&store)).unwrap();
    // A name from before the versions were part of it is read while the
    // versions are the ones such results were made at.
    let versions = (crate::SCENE_VERSION, seiza_compose::OUTPUT_VERSION);
    let earlier =
        (versions == crate::late_tools::EARLIER_VERSIONS).then_some(&step.earlier_identity);
    for identity in earlier.into_iter().chain([&step.identity]) {
        let path = result_path(&store, identity);
        write_fits(&path, &image).unwrap();
        let drawn = render(&document, &store, &Place::Final);
        assert!(drawn.not_drawn.is_empty(), "{:?}", drawn.not_drawn);
        assert!(close(at(&drawn, 350, 300), color, 1e-6));
        std::fs::remove_file(&path).unwrap();
    }
}

/// A tool among a layer's own steps reads the layer at full strength,
/// without the layer's mask, opacity, blend or clipping: they decide how
/// the layer joins the picture after the tool. Painting the layer's mask
/// or moving its opacity keeps the tool's result, and a result made before
/// the tool read the layer this way is still found for a layer with no
/// mask.
#[test]
fn a_layers_mask_and_opacity_do_not_change_what_its_tool_reads() {
    use crate::late_tools::{found_result, late_steps, render_input, result_path, write_fits};
    use crate::studio_model::{BlendMode, LayerSource, Stroke, StrokeMode};
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let oiii = document
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, LayerSource::Band { band } if band == "oiii"))
        .map(|layer| layer.id)
        .unwrap();
    let tool = crate::studio_model::tool_step(json!({ "provider": "nxt" }));
    let tool_id = tool.id;
    document.insert_layer_step(oiii, tool).unwrap();
    let late = |document: &Document| {
        late_steps(document, &store)
            .into_iter()
            .find(|step| step.id == tool_id)
            .unwrap()
    };
    let reads = |document: &Document| {
        render_input(
            document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            &late(document),
            None,
        )
        .unwrap()
        .image
        .data
    };
    let plain = late(&document);
    let plain_image = reads(&document);

    let mut changed = document.clone();
    let layer = changed.layer_mut(oiii).unwrap();
    layer.opacity = 0.4;
    layer.blend = BlendMode::Multiply;
    layer.name = "OIII signal".to_string();
    changed
        .paint_layer_mask(
            oiii,
            Stroke {
                points: vec![[350.0, 300.0]],
                radius: 60.0,
                hardness: 1.0,
                mode: StrokeMode::Add,
                opacity: None,
            },
        )
        .unwrap();
    assert_eq!(late(&changed).identity, plain.identity);
    assert_eq!(reads(&changed), plain_image);

    // A result kept under the name the layer's whole record gave it is
    // read while the layer has no mask, and not once it has one.
    std::fs::create_dir_all(crate::late_tools::folder(&store)).unwrap();
    let kept = result_path(&store, &plain.identities_with_layer_look[0]);
    assert_ne!(plain.identities_with_layer_look[0], plain.identity);
    write_fits(
        &kept,
        &crate::late_tools::seiza_stacking_image::Image {
            width: SIZE.0,
            height: SIZE.1,
            channels: 1,
            data: vec![0.5; SIZE.0 * SIZE.1],
        },
    )
    .unwrap();
    assert_eq!(found_result(&store, &plain).unwrap().result, kept);
    assert!(found_result(&store, &late(&changed)).is_none());
}

/// A result's identity follows what the store was prepared from, not the
/// store file's size and time: the same store written again keeps it.
#[test]
fn a_late_results_identity_does_not_follow_the_store_files_time() {
    use crate::late_tools::late_steps;
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    document.add_picture_step(crate::studio_model::tool_step(json!({ "provider": "nxt" })));
    let first = late_steps(&document, &store).pop().unwrap();
    // Written again, as on another computer: another time.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let store = narrowband_store(folder.path());
    let second = late_steps(&document, &store).pop().unwrap();
    assert_eq!(first.identity, second.identity);
    assert_ne!(first.earlier_identity, second.earlier_identity);
    // A store prepared from something else has another key.
    let options = StoreOptions {
        channels: NARROWBAND.iter().map(|name| name.to_string()).collect(),
        ..StoreOptions::new("channels:other")
    };
    let image = MemoryImage::new(
        ImageShape::new(64, 64, 2),
        Domain::Linear,
        vec![1.0; 64 * 64 * 2],
    )
    .unwrap();
    TileStore::create(&store, &image, &options).unwrap();
    assert_ne!(
        late_steps(&document, &store).pop().unwrap().identity,
        first.identity
    );
}

/// A render that is stopped ends with an error and no picture.
#[test]
fn a_stopped_render_ends_with_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let result = render_document(
        &full_document(),
        &store,
        &NoFiles,
        &ResultsBeside(store.clone()),
        &Place::Final,
        &RenderDocument {
            stop: Some(psf_studio_core::tools::host::CancelSignal::new(|| true)),
            ..RenderDocument::default()
        },
    );
    assert_eq!(result.err().as_deref(), Some("it was stopped"));
}

/// Progress only rises, and ends at 1.
#[test]
fn a_render_tells_its_progress() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let list = told.clone();
    // One thread, so the shares are told in order.
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(|| {
            render_document(
                &full_document(),
                &store,
                &NoFiles,
                &ResultsBeside(store.clone()),
                &Place::Final,
                &RenderDocument {
                    progress: Some(crate::render::Progress::new(move |share| {
                        list.lock().unwrap().push(share)
                    })),
                    ..RenderDocument::default()
                },
            )
            .unwrap()
        });
    let told = told.lock().unwrap();
    assert!(told.windows(2).all(|pair| pair[0] <= pair[1]), "{told:?}");
    assert_eq!(told.first(), Some(&0.0));
    assert_eq!(told.last(), Some(&1.0));
}

/// Renders a real picture, to measure a render and to compare it with an
/// export of PSF Studio. Run it with `--ignored` and:
///
/// - `PSF_STUDIO_RENDER_STORE`: the picture's store, with its record
///   beside it;
/// - `PSF_STUDIO_RENDER_DOCUMENT`: the picture's document;
/// - `PSF_STUDIO_RENDER_OUT`: where to write the picture, as a FITS file
///   of 32-bit floats, as PSF Studio exports one;
/// - `PSF_STUDIO_RENDER_VARIANT`: when set, the document with an automatic
///   Output stretch and a Tone step with Texture added is written there,
///   and nothing is rendered;
/// - `PSF_STUDIO_RENDER_COMPARE`: a FITS file of 32-bit floats PSF Studio
///   exported of the same picture, to say how far the render is from it.
#[test]
#[ignore = "needs a real picture: see its description"]
fn a_real_picture_renders() {
    let path = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let (Some(store), Some(document)) = (
        path("PSF_STUDIO_RENDER_STORE"),
        path("PSF_STUDIO_RENDER_DOCUMENT"),
    ) else {
        panic!("set PSF_STUDIO_RENDER_STORE and PSF_STUDIO_RENDER_DOCUMENT");
    };
    let mut picture = Document::from_json(&std::fs::read_to_string(&document).unwrap()).unwrap();
    if let Some(variant) = path("PSF_STUDIO_RENDER_VARIANT") {
        picture.add_picture_step(automatic_output_stretch());
        let mut settings = crate::tone_step::new_settings();
        settings["texture"] = json!(0.5);
        picture.add_picture_step(picture_step(crate::tone_step::OPERATION, settings));
        std::fs::write(&variant, picture.to_json()).unwrap();
        return;
    }
    let started = std::time::Instant::now();
    let rendered = render_document(
        &picture,
        &store,
        &crate::render::FilesFolder(crate::studio_model::layer_files_folder(&document)),
        &ResultsBeside(store.clone()),
        &Place::Final,
        &RenderDocument::default(),
    )
    .unwrap();
    println!(
        "{} x {} in {:.1} s, peak {}, not drawn: {:?}",
        rendered.image.width,
        rendered.image.height,
        started.elapsed().as_secs_f64(),
        rendered.peak,
        rendered.not_drawn
    );
    if let Some(other) = path("PSF_STUDIO_RENDER_COMPARE") {
        let other = seiza_image_io::open(&other).unwrap();
        assert_eq!(
            (other.width, other.height),
            (rendered.image.width, rendered.image.height)
        );
        let mut differences: Vec<f32> = rendered
            .image
            .data
            .iter()
            .zip(&other.samples)
            .map(|(a, b)| (a - b).abs())
            .collect();
        let mean = differences
            .iter()
            .map(|value| f64::from(*value))
            .sum::<f64>()
            / differences.len() as f64;
        differences.sort_by(f32::total_cmp);
        let at = |share: f64| differences[((differences.len() - 1) as f64 * share) as usize];
        println!(
            "from the export: mean {mean:e}, median {:e}, p99 {:e}, p99.9 {:e}, largest {:e}",
            at(0.5),
            at(0.99),
            at(0.999),
            at(1.0)
        );
    }
    if let Some(out) = path("PSF_STUDIO_RENDER_OUT") {
        crate::export::save(
            &out,
            rendered.image.width,
            rendered.image.height,
            &rendered.image.data,
            None,
            &[],
        )
        .unwrap();
    }
}

/// A stand-in for the tools of a computer: it offers the providers it is
/// given, halves every sample, and counts its runs.
struct Halving {
    offers: Vec<&'static str>,
    runs: std::sync::atomic::AtomicUsize,
}

impl Halving {
    fn offering(offers: &[&'static str]) -> Self {
        Self {
            offers: offers.to_vec(),
            runs: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn runs(&self) -> usize {
        self.runs.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl psf_studio_core::tools::host::ToolHost for Halving {
    fn schema(
        &self,
        provider: &str,
    ) -> Result<psf_studio_core::tools::host::ExternalToolSchema, String> {
        if !self.offers.contains(&provider) {
            return Err(format!("{provider} is not installed here"));
        }
        Ok(psf_studio_core::tools::host::ExternalToolSchema {
            schema_version: 6,
            cli_version: "halving 1".into(),
            key: provider.into(),
            name: "Halving".into(),
            ml_version: None,
            licensed: true,
            license_message: None,
            // A star removal has to be able to save its stars.
            parameters: if provider == "sxt" {
                serde_json::from_value(json!([{
                    "name": "stars",
                    "flag": "--stars",
                    "label": "Generate Star Image",
                    "description": "",
                    "kind": { "type": "bool", "default": false },
                }]))
                .unwrap()
            } else {
                Vec::new()
            },
        })
    }

    fn reads_holes(&self, _provider: &str) -> bool {
        true
    }

    fn version(
        &self,
        _provider: &str,
        _schema: &psf_studio_core::tools::host::ExternalToolSchema,
    ) -> String {
        "halving 1".into()
    }

    fn run(
        &self,
        _schema: &psf_studio_core::tools::host::ExternalToolSchema,
        _request: &psf_studio_core::tools::host::ExternalToolRequest,
        image: &psf_studio_core::tools::host::LinearImage,
        _headers: &[(String, seiza_fits::HeaderValue)],
        _cancel: Option<&psf_studio_core::tools::host::CancelSignal>,
        _progress: &mut dyn FnMut(f32, Option<&str>),
    ) -> Result<psf_studio_core::tools::host::ProcessedStackImage, String> {
        self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut image = image.clone();
        image.data.iter_mut().for_each(|sample| *sample *= 0.5);
        Ok(psf_studio_core::tools::host::ProcessedStackImage {
            image,
            stars: None,
            device: Some("test".into()),
            warnings: Vec::new(),
        })
    }
}

const NOISE_MODEL: &str = psf_studio_core::tools::steps::NOISE_MODEL;

/// Runs `step` of `document` on `host` with [`crate::late_tools::run_step`].
fn run_late(
    host: &Halving,
    document: &Document,
    store: &Path,
    files: &dyn crate::render::LayerFiles,
    step: &crate::late_tools::LateStep,
) -> Result<(), crate::late_tools::NotRun> {
    crate::late_tools::run_step(host, document, store, files, step, None, &|_| {})
}

/// The names of the files kept in the folder of `store`'s tool results.
fn kept_beside(store: &Path) -> Vec<String> {
    std::fs::read_dir(crate::late_tools::folder(store))
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().is_file())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// A star removal over a stretched picture keeps the stars it took out
/// unscreened, so the layer of its stars screens them back as they were:
/// in an SDR picture, and in an HDR one, where Seiza screens under the
/// picture's peak. The stand-in tool halves every sample, so half of the
/// picture is "stars".
#[test]
fn the_stars_a_removal_takes_out_after_the_stretch_screen_back_as_they_were() {
    use crate::late_tools::{late_steps, result_path, stars_path};
    for headroom in [None, Some(1.5)] {
        let folder = tempfile::tempdir().unwrap();
        let store = narrowband_store(folder.path());
        let mut document = bare(document(&NARROWBAND));
        document.headroom = headroom;
        stretch_inputs_with(&mut document, "auto-mtf");
        let before = render(&document, &store, &Place::Final);
        let mut tool = crate::studio_model::tool_step(json!({ "provider": "sxt" }));
        tool.band = None;
        document.add_picture_step(tool);
        let stars_layer = document.layers().last().unwrap().id;
        let host = Halving::offering(&["sxt"]);
        let step = late_steps(&document, &store).pop().unwrap();
        assert!(step.removes_stars());
        run_late(&host, &document, &store, &NoFiles, &step).unwrap();
        assert_eq!(host.runs(), 1);
        // The result and its stars are kept, and nothing else.
        let mut kept = kept_beside(&store);
        kept.sort();
        let name = |path: PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            kept,
            [
                name(result_path(&store, &step.identity)),
                name(stars_path(&store, &step.identity))
            ]
        );
        let after = render(&document, &store, &Place::Final);
        assert!(after.not_drawn.is_empty(), "{:?}", after.not_drawn);
        for (x, y) in PLACES {
            assert!(
                close(at(&after, x, y), at(&before, x, y), 1e-5),
                "headroom {headroom:?} at {x},{y}: {:?} and {:?}",
                at(&after, x, y),
                at(&before, x, y)
            );
        }
        // Without the layer of its stars, the picture is what the tool
        // made.
        document.layer_mut(stars_layer).unwrap().visible = false;
        let starless = render(&document, &store, &Place::Final);
        for (x, y) in PLACES {
            let half = at(&before, x, y).map(|channel| channel * 0.5);
            assert!(
                close(at(&starless, x, y), half, 1e-5),
                "headroom {headroom:?} at {x},{y}: {:?} and {half:?}",
                at(&starless, x, y)
            );
        }
    }
}

/// A tool whose image would be without the result of a tool before it
/// does not run and keeps nothing: its identity is the same once that tool
/// has run, so a result made without it would be read as the step's.
/// The Seiza star removal model reads linear images: as a step of the
/// picture, after the stretch, it is not run, on a computer that has it
/// too.
#[test]
fn the_seiza_star_removal_model_is_not_run_after_the_stretch() {
    use crate::late_tools::{
        found_result, late_steps, unavailable_in_order, NotRun, BEFORE_STRETCH_ONLY,
    };
    const MODEL: &str = psf_studio_core::tools::steps::STARLESS_MODEL;
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    document.add_picture_step(crate::studio_model::tool_step(json!({ "provider": MODEL })));
    let host = Halving::offering(&[MODEL]);
    let late = late_steps(&document, &store);
    let why = unavailable_in_order(&host, &late, &|step| found_result(&store, step).is_some());
    assert_eq!(why[0].as_deref(), Some(BEFORE_STRETCH_ONLY));
    let refused = run_late(&host, &document, &store, &NoFiles, &late[0]).unwrap_err();
    assert_eq!(refused, NotRun::Failed(BEFORE_STRETCH_ONLY.to_string()));
    assert!(found_result(&store, &late[0]).is_none());
}

#[test]
fn a_tool_does_not_run_on_an_image_without_the_tool_before_it() {
    use crate::late_tools::{
        found_result, late_steps, result_path, seiza_stacking_image::Image, unavailable_in_order,
        write_fits, NotRun,
    };
    use crate::scene::Awaited;
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let removal = crate::studio_model::tool_step(json!({ "provider": "sxt" }));
    let removal_id = removal.id;
    document.add_picture_step(removal);
    document.add_picture_step(crate::studio_model::tool_step(
        json!({ "provider": NOISE_MODEL }),
    ));
    // This computer has the noise tool, and not the star removal.
    let host = Halving::offering(&[NOISE_MODEL]);
    let late = late_steps(&document, &store);
    let (stars, noise) = (&late[0], &late[1]);
    assert_eq!(stars.id, removal_id);

    // The star removal cannot run, so the noise reduction is not run
    // either, and says which tool it waits for.
    let why = unavailable_in_order(&host, &late, &|step| found_result(&store, step).is_some());
    assert!(why[0].as_deref().unwrap().contains("not installed"));
    let waits = why[1].as_deref().unwrap();
    assert!(waits.contains("Star removal runs before it"), "{waits}");

    // Run all the same, it keeps nothing.
    let refused = run_late(&host, &document, &store, &NoFiles, noise).unwrap_err();
    assert_eq!(
        refused,
        NotRun::Incomplete(vec![Awaited::ToolResult("Star removal".to_string())])
    );
    let words = refused.to_string();
    assert!(
        words.contains("the result of Star removal, which has not run")
            && words.contains("No result was kept"),
        "{words}"
    );
    assert_eq!(host.runs(), 0);
    assert_eq!(found_result(&store, noise), None);
    assert_eq!(kept_beside(&store), Vec::<String>::new());

    // Once the star removal has run, the noise reduction runs on its
    // result, under the identity it had.
    let starless = Image {
        width: SIZE.0,
        height: SIZE.1,
        channels: 3,
        data: vec![0.25; SIZE.0 * SIZE.1 * 3],
    };
    write_fits(&result_path(&store, &stars.identity), &starless).unwrap();
    let again = late_steps(&document, &store);
    assert_eq!(again[1].identity, noise.identity);
    let why = unavailable_in_order(&host, &again, &|step| found_result(&store, step).is_some());
    assert_eq!(why, [None, None]);
    run_late(&host, &document, &store, &NoFiles, noise).unwrap();
    assert_eq!(host.runs(), 1);
    assert!(found_result(&store, noise).is_some());
    let drawn = render(&document, &store, &Place::Final);
    assert!(drawn.not_drawn.is_empty(), "{:?}", drawn.not_drawn);
    assert!(close(at(&drawn, 350, 300), [0.125; 3], 1e-4));

    // A star removal that is turned off is not part of the tool's image:
    // the tool runs without it.
    let mut off = document.clone();
    off.set_step_enabled(removal_id, false);
    std::fs::remove_dir_all(crate::late_tools::folder(&store)).unwrap();
    let late = late_steps(&off, &store);
    assert!(!late[0].enabled);
    run_late(&host, &off, &store, &NoFiles, &late[1]).unwrap();
    assert!(found_result(&store, &late[1]).is_some());
}

/// A tool whose image would be without a layer's file does not run and
/// keeps nothing: its identity is the same once the file is there.
#[test]
fn a_tool_does_not_run_on_an_image_without_a_layers_file() {
    use crate::late_tools::{found_result, late_steps, NotRun};
    use crate::render::FilesFolder;
    use crate::scene::Awaited;
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let files = folder.path().join("picture.files");
    let layer = document.add_file_layer("Retouched", layer_file(&files, SIZE, [0.25, 0.5, 0.75]));
    document.add_picture_step(crate::studio_model::tool_step(
        json!({ "provider": NOISE_MODEL }),
    ));
    let host = Halving::offering(&[NOISE_MODEL]);
    let noise = late_steps(&document, &store).pop().unwrap();

    let refused = run_late(&host, &document, &store, &NoFiles, &noise).unwrap_err();
    assert_eq!(
        refused,
        NotRun::Incomplete(vec![Awaited::File("Retouched (Retouched.tif)".to_string())])
    );
    let words = refused.to_string();
    assert!(
        words.contains("the file of the layer Retouched (Retouched.tif)"),
        "{words}"
    );
    assert_eq!(host.runs(), 0);
    assert_eq!(found_result(&store, &noise), None);
    assert_eq!(kept_beside(&store), Vec::<String>::new());

    // With the file in place the same step runs, under the same identity.
    assert_eq!(
        late_steps(&document, &store).pop().unwrap().identity,
        noise.identity
    );
    run_late(&host, &document, &store, &FilesFolder(files), &noise).unwrap();
    assert_eq!(host.runs(), 1);
    assert!(found_result(&store, &noise).is_some());

    // A file layer that is hidden is not part of the tool's image.
    let mut hidden = document.clone();
    hidden.layer_mut(layer).unwrap().visible = false;
    let noise = late_steps(&hidden, &store).pop().unwrap();
    run_late(&host, &hidden, &store, &NoFiles, &noise).unwrap();
    assert!(found_result(&store, &noise).is_some());
}

/// A tool stopped while its image is rendered ends as one stopped while
/// the tool runs does.
#[test]
fn a_tool_stopped_during_its_render_ends_as_stopped() {
    use crate::late_tools::{late_steps, run_step, NotRun};
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    document.add_picture_step(crate::studio_model::tool_step(
        json!({ "provider": NOISE_MODEL }),
    ));
    let host = Halving::offering(&[NOISE_MODEL]);
    let noise = late_steps(&document, &store).pop().unwrap();
    let stop = psf_studio_core::tools::host::CancelSignal::new(|| true);
    let stopped = run_step(
        &host,
        &document,
        &store,
        &NoFiles,
        &noise,
        Some(&stop),
        &|_| {},
    );
    assert_eq!(stopped, Err(NotRun::Stopped));
    assert_eq!(NotRun::Stopped.to_string(), crate::render::STOPPED);
    assert_eq!(host.runs(), 0);
}

/// A place whose step, layer, mask or input the document no longer has is
/// refused: a view of it would draw another picture.
#[test]
fn a_place_whose_row_is_gone_is_not_rendered() {
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let curves = picture_step("Curves", json!({ "amount": 0.3 }));
    let curves_id = curves.id;
    let curves_layer = document.add_picture_step(curves);
    let layer = document.layers()[0].id;
    let nowhere = uuid::Uuid::new_v4();
    let draw = |place: &Place| {
        render_document(
            &document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            place,
            &RenderDocument::default(),
        )
    };
    // The rows the document has are rendered.
    assert!(draw(&Place::Layer {
        layer: curves_layer,
        alone: false
    })
    .is_ok());
    assert!(draw(&Place::LayerMask(layer)).is_ok());
    let gone = [
        (
            Place::Input {
                channel: "ha".to_string(),
                after: Some(nowhere),
            },
            "its step is no longer",
        ),
        (
            Place::Input {
                channel: "ha".to_string(),
                after: Some(curves_id),
            },
            "not one of Ha's steps",
        ),
        (Place::InputResult("sii".to_string()), "no input named"),
        (
            Place::Layer {
                layer: nowhere,
                alone: false,
            },
            "its layer is no longer",
        ),
        (
            Place::Layer {
                layer: nowhere,
                alone: true,
            },
            "its layer is no longer",
        ),
        (
            Place::LayerEdit {
                layer,
                after: Some(nowhere),
            },
            "its step is no longer",
        ),
        (Place::LayerMask(nowhere), "its layer is no longer"),
        (Place::Mask(nowhere), "its mask is no longer"),
    ];
    for (place, words) in gone {
        match draw(&place) {
            Ok(_) => panic!("{place:?} was rendered"),
            Err(error) => assert!(
                error.starts_with("this place cannot be rendered") && error.contains(words),
                "{place:?}: {error}"
            ),
        }
    }
}

/// The picture is rendered whole for the steps that read samples of it
/// only when the view draws one of them: an input's place and a mask's
/// stop before them all.
#[test]
fn a_place_before_the_pictures_steps_does_not_sample_the_picture() {
    use crate::render::SAMPLED_PICTURES;
    let folder = tempfile::tempdir().unwrap();
    let store = narrowband_store(folder.path());
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    let before = render(&document, &store, &Place::InputResult("ha".to_string()));
    let combined_before = render(&document, &store, &Place::Combined);
    let mut settings = crate::tone_step::new_settings();
    settings["texture"] = json!(0.8);
    document.add_picture_step(picture_step(crate::tone_step::OPERATION, settings));
    document.add_picture_step(automatic_output_stretch());
    assert!(crate::scene::needs_picture(&document));
    let sampled = |place: &Place| {
        let from = SAMPLED_PICTURES.with(|count| count.get());
        let rendered = render(&document, &store, place);
        (rendered, SAMPLED_PICTURES.with(|count| count.get()) - from)
    };
    let (_, of_final) = sampled(&Place::Final);
    assert_eq!(of_final, 1);
    let layer = document.layers()[0].id;
    for place in [
        Place::InputResult("ha".to_string()),
        Place::Input {
            channel: "oiii".to_string(),
            after: None,
        },
        Place::LayerMask(layer),
        Place::Layer { layer, alone: true },
    ] {
        let (_, count) = sampled(&place);
        assert_eq!(count, 0, "{place:?}");
    }
    // The same pixels as before the steps were added.
    let (input, _) = sampled(&Place::InputResult("ha".to_string()));
    assert_eq!(bytes(&input), bytes(&before));
    // The layers beneath the picture's steps read no samples of it either.
    let top_band = document
        .layers()
        .iter()
        .rfind(|layer| !layer.source.is_adjustment())
        .unwrap()
        .id;
    let (beneath, count) = sampled(&Place::Layer {
        layer: top_band,
        alone: false,
    });
    assert_eq!(count, 0);
    assert_eq!(bytes(&beneath), bytes(&combined_before));
}

/// An adjustment of an input, after its stretch, changes the input
/// wherever it is shown: in the picture and in the input's own pane, and
/// not before the step's place in the input's list.
#[test]
fn an_inputs_adjustment_changes_the_input_wherever_it_is_shown() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    let stretch = crate::studio_model::input_steps(&document, "red")
        .into_iter()
        .find(|listed| document.step(listed.id).unwrap().1.kind.name() == flow_operations::STRETCH)
        .unwrap()
        .id;
    let alone = |document: &Document, after| {
        render(
            document,
            &store,
            &Place::Input {
                channel: "red".to_string(),
                after: Some(after),
            },
        )
    };
    let before = render(&document, &store, &Place::Final);
    let stretched_before = alone(&document, stretch);
    let mut exposure = crate::scene::operation("Exposure", Accepts::Display).for_band("red");
    let StepKind::Operation { settings, .. } = &mut exposure.kind else {
        unreachable!()
    };
    settings["amount"] = json!(-1.0);
    let id = exposure.id;
    document
        .insert_step(StageKind::Stretch, usize::MAX, exposure)
        .unwrap();
    let after = render(&document, &store, &Place::Final);
    assert!(after.not_drawn.is_empty(), "{:?}", after.not_drawn);
    let (x, y) = (350, 300);
    let (was, now) = (at(&before, x, y), at(&after, x, y));
    // Red is darker; green and blue change only by the red layer's share
    // of them in the working space.
    assert!(now[0] < was[0] * 0.8, "{was:?} and {now:?}");
    assert!(
        now[1] / was[1] > now[0] / was[0] && now[2] / was[2] > now[0] / was[0],
        "{was:?} and {now:?}"
    );
    // The input's own pane shows it from the step on, and not at its
    // stretch, before it.
    assert!(at(&alone(&document, id), x, y)[0] < at(&stretched_before, x, y)[0] * 0.8);
    assert!(close(
        at(&alone(&document, stretch), x, y),
        at(&stretched_before, x, y),
        1e-4
    ));
}

/// An input takes the steps that work on the whole image too, as a layer
/// does: Tone on red darkens red wherever red is shown, in the picture
/// and in the input's own pane, and is drawn. For its group, it darkens
/// each of the group's inputs.
#[test]
fn an_input_takes_a_step_that_works_on_the_whole_image() {
    use crate::studio_model::{InHand, StepTarget};
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    let before = render(&document, &store, &Place::Final);
    let tone = picture_step(crate::tone_step::OPERATION, json!({ "exposure": -1.0 }));
    let id = tone.id;
    let row = document
        .add_step(
            &StepTarget::Input("red".to_string()),
            tone,
            &InHand::input("red"),
        )
        .unwrap();
    assert_eq!(
        row,
        crate::studio_model::Row::InputStep {
            channel: "red".to_string(),
            step: id
        }
    );
    let after = render(&document, &store, &Place::Final);
    assert!(after.not_drawn.is_empty(), "{:?}", after.not_drawn);
    let (x, y) = (350, 300);
    let (was, now) = (at(&before, x, y), at(&after, x, y));
    assert!(now[0] < was[0] * 0.8, "{was:?} and {now:?}");
    assert!(now[1] / was[1] > now[0] / was[0], "{was:?} and {now:?}");
    // The input's own pane shows it from the step on.
    let alone = |document: &Document, after| {
        render(
            document,
            &store,
            &Place::Input {
                channel: "red".to_string(),
                after: Some(after),
            },
        )
    };
    let stretch = crate::studio_model::input_steps(&document, "red")
        .into_iter()
        .find(|listed| document.step(listed.id).unwrap().1.kind.name() == flow_operations::STRETCH)
        .unwrap()
        .id;
    assert!(at(&alone(&document, id), x, y)[0] < at(&alone(&document, stretch), x, y)[0] * 0.8);

    // For the group, green and blue darken as red does.
    document
        .set_step_target(id, Some("red"), &StepTarget::InputGroup("rgb".to_string()))
        .unwrap();
    let grouped = render(&document, &store, &Place::Final);
    assert!(grouped.not_drawn.is_empty(), "{:?}", grouped.not_drawn);
    let all = at(&grouped, x, y);
    assert!(
        all[1] < was[1] * 0.8 && all[2] < was[2] * 0.8,
        "{was:?} and {all:?}"
    );
}

/// An adjustment of a group of inputs set to work on them combined is
/// drawn once on a group of layers that shows all of that group's inputs, on what they make together, so a
/// color step works on the color image: Saturation of red, green and blue
/// at its highest deepens the picture's color there. With the layers in no
/// group it is drawn on each input alone, one tinted channel at a time,
/// which does not deepen the picture's color.
#[test]
fn a_group_of_inputs_is_adjusted_together_where_one_group_of_layers_shows_it() {
    use crate::studio_model::{InHand, StepTarget};
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut apart = bare(document(&names));
    stretch_inputs_with(&mut apart, "asinh");
    let plain = apart.clone();
    let mut saturation = crate::scene::operation("Saturation", Accepts::Display);
    let StepKind::Operation { settings, .. } = &mut saturation.kind else {
        unreachable!()
    };
    let (_, highest) = crate::scene::amount_range("Saturation").unwrap();
    settings["amount"] = json!(highest);
    apart
        .add_step(
            &StepTarget::InputGroup("rgb".to_string()),
            saturation,
            &InHand::input("red"),
        )
        .unwrap();
    // The step set to work on the inputs combined changes nothing while
    // no group of layers shows them all.
    let step = apart
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.kind.name() == "Saturation")
        .unwrap()
        .id;
    let each = at(&render(&apart, &store, &Place::Final), 350, 300);
    assert!(apart.set_step_combined(step, true));
    assert!(close(
        at(&render(&apart, &store, &Place::Final), 350, 300),
        each,
        1e-6
    ));
    // The same picture with its three layers in one group.
    let mut grouped = apart.clone();
    let ids: Vec<_> = grouped.layers().iter().map(|layer| layer.id).collect();
    let group = grouped.group_layer(ids[0]).unwrap();
    for id in &ids[1..] {
        let under = grouped
            .layers()
            .iter()
            .position(|layer| layer.id == group)
            .unwrap();
        assert!(grouped.place_layer(*id, under, Some(group)));
    }
    assert_eq!(apart.inputs_shown_together(group), None);
    assert_eq!(grouped.inputs_shown_together(group).as_deref(), Some("rgb"));
    let spread = |document: &Document| {
        let rendered = render(document, &store, &Place::Final);
        assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
        let pixel = at(&rendered, 350, 300);
        let (low, high) = pixel
            .iter()
            .take(3)
            .fold((f32::MAX, f32::MIN), |(low, high), value| {
                (low.min(*value), high.max(*value))
            });
        high - low
    };
    let (before, alone, together) = (spread(&plain), spread(&apart), spread(&grouped));
    // Set back to each input, the group of layers draws it as the layers
    // apart do.
    let mut split = grouped.clone();
    assert!(split.set_step_combined(step, false));
    assert!((spread(&split) - alone).abs() < 1e-4);
    assert!(before > 0.02, "the sky has a color: {before}");
    assert!(together > before * 1.3, "{together} and {before}");
    assert!(alone < before, "{alone} and {before}");
}

/// A group of layers that shows red, green and blue can be stretched after
/// they are combined, while still linear: the inputs' stretches are turned
/// off and the group gets an Output stretch of its own, which is drawn.
/// Turned back, the picture is as it was.
#[test]
fn a_group_of_stacks_is_stretched_after_it_is_combined() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    let ids: Vec<_> = document.layers().iter().map(|layer| layer.id).collect();
    let group = document.group_layer(ids[0]).unwrap();
    for id in &ids[1..] {
        let under = document
            .layers()
            .iter()
            .position(|layer| layer.id == group)
            .unwrap();
        assert!(document.place_layer(*id, under, Some(group)));
    }
    assert_eq!(document.stretches_after_combining(group), Some(false));
    let each = render(&document, &store, &Place::Final);

    assert!(document.set_stretch_after_combining(group, true));
    assert_eq!(document.stretches_after_combining(group), Some(true));
    let after = render(&document, &store, &Place::Final);
    assert!(after.not_drawn.is_empty(), "{:?}", after.not_drawn);
    let (x, y) = (350, 300);
    let (was, now) = (at(&each, x, y), at(&after, x, y));
    // Stretched, and by another stretch than each input's.
    assert!(now[1] > 0.05, "{now:?}");
    assert!(!close(now, was, 1e-3), "{was:?} and {now:?}");

    assert!(document.set_stretch_after_combining(group, false));
    assert_eq!(document.stretches_after_combining(group), Some(false));
    assert!(close(
        at(&render(&document, &store, &Place::Final), x, y),
        was,
        1e-5
    ));
}

/// A group's own stretch after combining is drawn: a stronger stretch gives
/// a brighter picture, and a stretch Seiza resolves from the picture, such
/// as the automatic midtones stretch, is resolved from the group's members
/// while they are linear.
#[test]
fn a_group_stretched_after_combining_is_drawn_with_its_own_stretch() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    let ids: Vec<_> = document.layers().iter().map(|layer| layer.id).collect();
    let group = document.group_layer(ids[0]).unwrap();
    for id in &ids[1..] {
        let under = document
            .layers()
            .iter()
            .position(|layer| layer.id == group)
            .unwrap();
        assert!(document.place_layer(*id, under, Some(group)));
    }
    assert!(document.set_stretch_after_combining(group, true));
    let own = document
        .layers()
        .iter()
        .find(|layer| layer.id == group)
        .unwrap()
        .steps[0]
        .id;
    // The middle value of the picture's green.
    let mut drawn = |model: serde_json::Value| {
        assert!(
            document.set_step_settings(own, json!({ "color_strategy": "linked", "model": model }))
        );
        let rendered = render(&document, &store, &Place::Final);
        assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
        let mut green: Vec<f32> = rendered
            .image
            .data
            .chunks(3)
            .map(|pixel| pixel[1])
            .collect();
        green.sort_by(f32::total_cmp);
        green[green.len() / 2]
    };
    let midtones =
        |median: f64| json!({ "type": "auto-mtf", "target_median": median, "shadows_clip": -2.8 });
    let (dark, bright) = (drawn(midtones(0.1)), drawn(midtones(0.3)));
    // The stretch brings the sky near the level it is set to.
    assert!((0.03..0.2).contains(&dark), "{dark}");
    assert!((0.2..0.45).contains(&bright), "{bright}");
    // A stretch with settings of its own, resolved without the picture, is
    // drawn too.
    let asinh = |strength: f64| {
        let mut model = crate::scene::new_stretch("asinh");
        model["strength"] = json!(strength);
        model
    };
    let (weak, strong) = (drawn(asinh(1.0)), drawn(asinh(200.0)));
    assert!(strong > weak * 1.5, "{weak} and {strong}");
}

/// A layer that shows its input before the input's Stretch steps is drawn
/// by its own stretch alone: the same picture as when the input has no
/// stretch that is on. Without the choice, the layer's stretch is a second
/// stretch of the stretched input.
#[test]
fn a_layer_shows_its_input_before_the_stretch_and_stretches_it_itself() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["luminance"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let asinh = |strength: f64| {
        let mut model = crate::scene::new_stretch("asinh");
        model["strength"] = json!(strength);
        json!({ "color_strategy": "linked", "model": model })
    };
    let middle = |document: &Document| {
        let rendered = render(document, &store, &Place::Final);
        assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
        let mut values: Vec<f32> = rendered
            .image
            .data
            .chunks(3)
            .map(|pixel| pixel[1])
            .collect();
        values.sort_by(f32::total_cmp);
        values[values.len() / 2]
    };
    let mut document = bare(document(&names));
    let first = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.kind.name() == flow_operations::STRETCH)
        .unwrap()
        .id;
    assert!(document.set_step_settings(first, asinh(20.0)));
    let beneath = middle(&document);

    // A second layer of the input, over the first, with a stretch of its
    // own.
    let second = document.add_layer_showing(
        "luminance",
        None,
        0.0,
        0.0,
        crate::studio_model::BlendMode::Normal,
    );
    // The new layer covers the first, and shows the input in gray.
    let stretched_once = middle(&document);
    document
        .insert_layer_step(
            second,
            picture_step(flow_operations::OUTPUT_STRETCH, asinh(50.0)),
        )
        .unwrap();
    // It stretches the stretched input.
    let twice = middle(&document);
    assert!(twice > stretched_once * 1.2, "{stretched_once} and {twice}");

    // What the layer's stretch gives of the input with no other stretch.
    let mut unstretched = document.clone();
    assert!(unstretched.set_step_enabled(first, false));
    let alone = middle(&unstretched);
    assert!((alone - twice).abs() > 0.02, "{alone} and {twice}");

    // Shown before the input's stretch, the layer is drawn so, while the
    // input keeps its stretch.
    document.layer_mut(second).unwrap().before_stretch = true;
    let before = middle(&document);
    assert!((before - alone).abs() < 1e-4, "{before} and {alone}");
    // The layer beneath still shows the input after its own stretch.
    document.layer_mut(second).unwrap().visible = false;
    assert!((middle(&document) - beneath).abs() < 1e-4);
    // With its own stretch off, nothing else stretches the layer, so it
    // shows the input after its Stretch steps as any layer does.
    document.layer_mut(second).unwrap().visible = true;
    let own = document
        .layers()
        .iter()
        .find(|layer| layer.id == second)
        .unwrap()
        .steps[0]
        .id;
    assert!(document.set_step_enabled(own, false));
    let off = middle(&document);
    assert!(
        (off - stretched_once).abs() < 1e-4,
        "{off} and {stretched_once}"
    );
}

/// Two inputs whose first stretches are linked are resolved from their
/// samples together: an input that is brighter everywhere, as hydrogen is
/// in a frame it fills, stays brighter. Each stretched on its own, the two
/// skies land on one level.
#[test]
fn linked_first_stretches_keep_one_input_brighter_than_the_other() {
    let folder = tempfile::tempdir().unwrap();
    // The second input's sky is a quarter darker than the first's. Both
    // stay well under half of the brightest sample, as a real sky does.
    let sky = sky(SIZE.0, SIZE.1);
    let filled = move |channel: usize, x: usize, y: usize| match channel {
        0 => sky(0, x, y),
        _ => sky(1, x, y) - 50.0,
    };
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &NARROWBAND, &filled);
    let mut document = bare(document(&NARROWBAND));
    stretch_inputs_with(&mut document, "auto-mtf");
    // The middle value of each input, drawn alone in gray.
    let middle = |document: &Document, input: &str| {
        let rendered = render(document, &store, &Place::InputResult(input.to_string()));
        assert!(rendered.not_drawn.is_empty(), "{:?}", rendered.not_drawn);
        let mut values: Vec<f32> = rendered
            .image
            .data
            .chunks(3)
            .map(|pixel| pixel[0])
            .collect();
        values.sort_by(f32::total_cmp);
        values[values.len() / 2]
    };
    let (ha, oiii) = (middle(&document, "ha"), middle(&document, "oiii"));
    assert!((ha - oiii).abs() < 0.02, "{ha} and {oiii}");

    let inputs: Vec<String> = NARROWBAND.iter().map(|name| name.to_string()).collect();
    assert!(document.link_stretches(&inputs));
    let (ha, oiii) = (middle(&document, "ha"), middle(&document, "oiii"));
    assert!(ha > oiii + 0.1, "{ha} and {oiii}");
    // The picture is drawn with the same stretches as each input alone.
    let picture = render(&document, &store, &Place::Final);
    assert!(picture.not_drawn.is_empty(), "{:?}", picture.not_drawn);

    assert!(document.unlink_stretch("ha"));
    let (ha, oiii) = (middle(&document, "ha"), middle(&document, "oiii"));
    assert!((ha - oiii).abs() < 0.02, "{ha} and {oiii}");
}

/// An input's adjustment moved to all of its color group, then to every
/// input, darkens each input it now applies to, and is drawn.
#[test]
fn an_adjustment_of_a_group_or_of_every_input_changes_each_of_them() {
    use crate::studio_model::StepTarget;
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    let before = render(&document, &store, &Place::Final);
    let mut exposure = crate::scene::operation("Exposure", Accepts::Display).for_band("red");
    let StepKind::Operation { settings, .. } = &mut exposure.kind else {
        unreachable!()
    };
    settings["amount"] = json!(-1.0);
    let id = exposure.id;
    document
        .insert_step(StageKind::Stretch, usize::MAX, exposure)
        .unwrap();
    let (x, y) = (350, 300);
    let was = at(&before, x, y);
    for scope in [
        StepTarget::InputGroup("rgb".to_string()),
        StepTarget::EveryInput,
    ] {
        document.set_step_target(id, Some("red"), &scope).unwrap();
        let after = render(&document, &store, &Place::Final);
        assert!(
            after.not_drawn.is_empty(),
            "{scope:?}: {:?}",
            after.not_drawn
        );
        let now = at(&after, x, y);
        for channel in 0..3 {
            assert!(
                now[channel] < was[channel] * 0.8,
                "{scope:?}, channel {channel}: {was:?} and {now:?}"
            );
        }
    }
}

/// A layer's own step that works on the whole image, such as Tone and
/// color, changes that layer alone: the layer and the step are drawn as a
/// group of their own.
#[test]
fn a_layers_own_tone_changes_that_layer_alone() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    let red = document
        .layers()
        .iter()
        .find(|layer| matches!(&layer.source, crate::studio_model::LayerSource::Band { band } if band == "red"))
        .unwrap()
        .id;
    let before = render(&document, &store, &Place::Final);
    let tone = picture_step(crate::tone_step::OPERATION, json!({ "exposure": 1.0 }));
    document.insert_layer_step(red, tone).unwrap();
    let after = render(&document, &store, &Place::Final);
    assert!(after.not_drawn.is_empty(), "{:?}", after.not_drawn);
    let (x, y) = (10, 10);
    let (was, now) = (at(&before, x, y), at(&after, x, y));
    assert!(now[0] > was[0] * 1.2, "{was:?} and {now:?}");
    // Green and blue move only by the red layer's share of them.
    assert!(
        now[1] / was[1] < now[0] / was[0] && now[2] / was[2] < now[0] / was[0],
        "{was:?} and {now:?}"
    );
}

/// A white balance layer given to a group becomes the group's own step,
/// as a saturation does, and is drawn: it changes what the group's members
/// make together.
#[test]
fn a_white_balance_can_be_a_groups_own_step() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    let bottom = document.layers()[0].id;
    let group = document.group_layer(bottom).unwrap();
    let before = render(&document, &store, &Place::Final);
    let balance = picture_step("White balance", json!({ "temperature": 0.8 }));
    let step = balance.id;
    let layer = document.add_picture_step(balance);
    let attached = document.attach_adjustment(layer, group).unwrap();
    assert_eq!(attached, step);
    assert_eq!(document.layer_of_step(step), Some(group));
    let after = render(&document, &store, &Place::Final);
    assert!(after.not_drawn.is_empty(), "{:?}", after.not_drawn);
    let (x, y) = (350, 300);
    assert!(!close(at(&before, x, y), at(&after, x, y), 1e-4));
}

/// An adjustment of a color group, after the stretch, changes each of the
/// group's inputs.
#[test]
fn a_color_groups_adjustment_changes_each_of_its_inputs() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["red", "green", "blue"];
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &sky(SIZE.0, SIZE.1));
    let mut document = bare(document(&names));
    stretch_inputs_with(&mut document, "asinh");
    let before = render(&document, &store, &Place::Final);
    let mut exposure = crate::scene::operation("Exposure", Accepts::Display).for_band("rgb");
    let StepKind::Operation { settings, .. } = &mut exposure.kind else {
        unreachable!()
    };
    settings["amount"] = json!(-1.0);
    document
        .insert_step(StageKind::Stretch, usize::MAX, exposure)
        .unwrap();
    for channel in names {
        assert_eq!(
            crate::studio_model::input_steps(&document, channel)
                .iter()
                .filter(|listed| listed.shared)
                .filter(|listed| document.step(listed.id).unwrap().1.kind.name() == "Exposure")
                .count(),
            1,
            "{channel}"
        );
    }
    let after = render(&document, &store, &Place::Final);
    assert!(after.not_drawn.is_empty(), "{:?}", after.not_drawn);
    let (was, now) = (at(&before, 350, 300), at(&after, 350, 300));
    for channel in 0..3 {
        assert!(now[channel] < was[channel] * 0.8, "{was:?} and {now:?}");
    }
}

/// Times a render of a real picture: `PSF_STUDIO_TIMING_DOC` and
/// `PSF_STUDIO_TIMING_STORE` name a document and its store. Run with
/// `--ignored --nocapture` and `PSF_STUDIO_TIMING=1` to see each plane.
#[test]
#[ignore]
fn time_a_real_render() {
    let (Some(doc), Some(store)) = (
        std::env::var_os("PSF_STUDIO_TIMING_DOC"),
        std::env::var_os("PSF_STUDIO_TIMING_STORE"),
    ) else {
        return;
    };
    let document: Document = serde_json::from_str(&std::fs::read_to_string(doc).unwrap()).unwrap();
    let started = std::time::Instant::now();
    let rendered = render(&document, Path::new(&store), &Place::Final);
    eprintln!(
        "final: {:?}, not drawn {:?}",
        started.elapsed(),
        rendered.not_drawn
    );
}

/// A Star stretch stretches the stars of any group together, over one
/// range, or the stars of one input alone.
#[test]
fn a_star_stretch_takes_the_stars_of_any_group_or_of_one_input() {
    use crate::derived::DerivedKind;
    use crate::studio_model::StepTarget;
    let folder = tempfile::tempdir().unwrap();
    let names = ["ha", "oiii", "ha@stars", "oiii@stars"];
    let pixel = starless_and_stars(SIZE.0, SIZE.1, 2);
    let store = write_store(folder.path(), SIZE.0, SIZE.1, &names, &pixel);
    let mut document = bare(document(&names));
    // Each plane of stretched stars the picture waits for: which of the
    // stars it is, and how many bands it reads.
    let stretched = |document: &Document| -> Vec<(usize, usize)> {
        let (_, bands) = crate::store_tiles::open_store(&store).unwrap();
        let (mut scene, states) = crate::scene::scene(
            document,
            &bands,
            &Place::Final.view(),
            0,
            None,
            &mut Default::default(),
            &[],
        );
        scene.stretches = std::sync::Arc::new(bands.stretches(&states).unwrap());
        let mut found: Vec<(usize, usize)> = scene
            .missing_planes()
            .into_iter()
            .filter_map(|key| match key.kind {
                DerivedKind::StretchedStars { pick, .. } => Some((pick, key.bands.len())),
                _ => None,
            })
            .collect();
        found.sort_unstable();
        found
    };
    assert!(stretched(&document).is_empty());

    let mut step = crate::scene::operation(flow_operations::STAR_STRETCH, Accepts::Linear);
    step.band = Some("lines@stars".to_string());
    let id = step.id;
    let end = document.stage(StageKind::Stretch).steps.len();
    document.insert_step(StageKind::Stretch, end, step).unwrap();
    // Both inputs and the stars of both, for each of the two.
    assert_eq!(stretched(&document), [(0, 4), (1, 4)]);

    document
        .set_step_target(
            id,
            Some("ha@stars"),
            &StepTarget::Input("ha@stars".to_string()),
        )
        .unwrap();
    assert_eq!(stretched(&document), [(0, 2)]);
}

/// A Star stretch step of the stars of red, green and blue together.
pub(crate) fn rgb_star_stretch() -> crate::studio_model::StepRecord {
    let mut step = crate::scene::operation(flow_operations::STAR_STRETCH, Accepts::Linear);
    step.band = Some("rgb@stars".to_string());
    step
}
