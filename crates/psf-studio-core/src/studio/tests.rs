use super::test_steps::{BoxBlur, Gain, Sharpen, Stretch};
use super::*;
use crate::image_steps::{Accepts, Domain, ImageShape, Region};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use uuid::Uuid;

const WIDTH: usize = 160;
const HEIGHT: usize = 96;

fn shape(channels: usize) -> ImageShape {
    ImageShape::new(WIDTH, HEIGHT, channels)
}

/// A smooth image with a slope, so that position and neighbors both matter.
fn image(channels: usize) -> Arc<MemoryImage> {
    let samples = (0..WIDTH * HEIGHT * channels)
        .map(|index| {
            let pixel = index / channels;
            let (x, y) = ((pixel % WIDTH) as f32, (pixel / WIDTH) as f32);
            1.0 + 0.3 * (x * 0.21).sin() * (y * 0.17).cos()
                + 0.004 * x
                + 0.1 * (index % channels) as f32
        })
        .collect();
    Arc::new(MemoryImage::new(shape(channels), Domain::Linear, samples).unwrap())
}

fn regions() -> [Region; 5] {
    [
        Region::new(40, 30, 50, 40),
        Region::new(0, 0, 30, 20),
        Region::new(3, 5, 40, 40),
        Region::new(WIDTH - 21, HEIGHT - 13, 21, 13),
        Region::whole(WIDTH, HEIGHT),
    ]
}

/// The largest difference between a region read and the same pixels of a
/// whole-image read.
fn worst_mismatch(reader: &dyn RegionReader) -> f32 {
    let shape = reader.shape();
    let whole = reader.read(shape.region()).unwrap();
    let mut worst = 0f32;
    for region in regions() {
        let part = reader.read(region).unwrap();
        let reference = region.copy_from(&whole, shape).unwrap();
        for (a, b) in part.iter().zip(&reference) {
            worst = worst.max((a - b).abs());
        }
    }
    worst
}

/// `document` as a build from before steps on the picture were layers
/// wrote it, with `steps` in its Finish stage, the first to run first.
fn written_with_finish_steps(document: &Document, steps: &[StepRecord]) -> String {
    let mut written: serde_json::Value = serde_json::from_str(&document.to_json()).unwrap();
    written["stages"][StageKind::Finish as usize]["steps"] = serde_json::to_value(steps).unwrap();
    written.to_string()
}

fn dab(x: f32, y: f32, radius: f32, mode: StrokeMode) -> Stroke {
    Stroke {
        points: vec![[x, y]],
        radius,
        hardness: 0.5,
        mode,
        opacity: None,
    }
}

// ---- readers and steps -------------------------------------------------

#[test]
fn stacked_steps_read_any_region_as_the_whole_image_does() {
    for channels in [1, 3] {
        let pipeline = Pipeline::new(vec![
            Arc::new(BoxBlur { radius: 3 }),
            Arc::new(Gain(1.5)),
            Arc::new(BoxBlur { radius: 2 }),
        ]);
        assert_eq!(pipeline.padding(), 5);
        let reader = pipeline.over(image(channels)).unwrap();
        assert_eq!(worst_mismatch(reader.as_ref()), 0.0);
    }
}

#[test]
fn a_step_is_refused_where_its_samples_are_wrong() {
    let stretched = Pipeline::new(vec![Arc::new(Stretch)])
        .over(image(1))
        .unwrap();
    assert_eq!(stretched.domain(), Domain::Display);
    let refused = Applied::new(stretched, Arc::new(Sharpen));
    let Err(StudioError::Domain(refusal)) = refused else {
        panic!("a linear step was applied to display samples");
    };
    assert_eq!(refusal.expected, Domain::Linear);
    assert_eq!(refusal.given, Domain::Display);
}

// ---- memory ------------------------------------------------------------

/// Records the largest block any read asked a source for.
struct Watched {
    inner: Arc<MemoryImage>,
    largest_read: AtomicU64,
}

impl RegionReader for Watched {
    fn shape(&self) -> ImageShape {
        self.inner.shape()
    }
    fn domain(&self) -> Domain {
        self.inner.domain()
    }
    fn peak_bytes(&self, region: Region) -> u64 {
        self.inner.peak_bytes(region)
    }
    fn read(&self, region: Region) -> Result<Vec<f32>, StudioError> {
        self.largest_read
            .fetch_max(self.inner.peak_bytes(region), Ordering::Relaxed);
        self.inner.read(region)
    }
}

#[test]
fn a_read_reports_its_price_before_it_runs() {
    let source = image(1);
    let region = Region::new(40, 30, 50, 40);
    assert_eq!(source.peak_bytes(region), 50 * 40 * 4);
    // Sharpen pads by 8 and holds its input, its result and 8 working copies.
    let sharpened = Applied::new(source, Arc::new(Sharpen)).unwrap();
    assert_eq!(sharpened.peak_bytes(region), 66 * 56 * 4 * 10);
}

#[test]
fn a_read_over_budget_is_cut_into_tiles_and_gives_the_same_samples() {
    let watched = Arc::new(Watched {
        inner: image(3),
        largest_read: AtomicU64::new(0),
    });
    let pipeline = Pipeline::new(vec![Arc::new(BoxBlur { radius: 4 }), Arc::new(Gain(0.5))]);
    let reader = pipeline.over(watched.clone()).unwrap();
    let whole = shape(3).region();
    let uncut = reader.read(whole).unwrap();
    let uncut_read = watched.largest_read.swap(0, Ordering::Relaxed);

    let budget = MemoryBudget {
        bytes: reader.peak_bytes(whole) / 6,
        smallest_tile: 16,
    };
    let tiled = read_within(reader.as_ref(), whole, budget).unwrap();
    assert_eq!(tiled, uncut);
    // No tile's read from the source came near the whole image.
    let tiled_read = watched.largest_read.load(Ordering::Relaxed);
    assert!(
        tiled_read * 3 < uncut_read,
        "{tiled_read} against {uncut_read}"
    );
}

#[test]
fn a_read_that_cannot_fit_is_refused_with_both_numbers() {
    let reader = Pipeline::new(vec![Arc::new(Sharpen)])
        .over(image(1))
        .unwrap();
    let budget = MemoryBudget {
        bytes: 1024,
        smallest_tile: 32,
    };
    let refused = read_within(reader.as_ref(), shape(1).region(), budget);
    let Err(StudioError::OverBudget {
        tile,
        needed,
        limit,
    }) = refused
    else {
        panic!("a read over budget went ahead");
    };
    assert_eq!((tile, limit), (32, 1024));
    // The price is that of a tile inside the image, padded by 8 on every
    // side, not of the corner tile, which is padded on two.
    assert_eq!(needed, 48 * 48 * 4 * 10);
}

// ---- views at a pyramid level -----------------------------------------

#[test]
fn the_level_follows_the_zoom_and_never_undersamples() {
    assert_eq!(level_for_zoom(1.0, 7), 0);
    assert_eq!(level_for_zoom(2.0, 7), 0);
    assert_eq!(level_for_zoom(0.51, 7), 0);
    assert_eq!(level_for_zoom(0.5, 7), 1);
    assert_eq!(level_for_zoom(0.1, 7), 3);
    assert_eq!(level_for_zoom(0.0001, 7), 6);
    assert_eq!(level_for_zoom(0.0, 7), 6);
}

#[test]
fn a_reduced_view_scales_radii_and_names_the_steps_it_leaves_out() {
    let source = image(1);
    let pipeline = Pipeline::new(vec![
        Arc::new(Sharpen),
        Arc::new(BoxBlur { radius: 8 }),
        Arc::new(Gain(2.0)),
    ]);
    let level = 2;
    let view = pipeline
        .over_level(Arc::new(source.reduced(level)), level)
        .unwrap();
    assert_eq!(view.omitted, ["Sharpen"]);

    // The view is close to the full-resolution result reduced, without the
    // step it left out.
    let shown = view.reader.read(view.reader.shape().region()).unwrap();
    let without_sharpen = Pipeline::new(pipeline.steps()[1..].to_vec())
        .over(source.clone())
        .unwrap();
    let full = without_sharpen.read(shape(1).region()).unwrap();
    let reduced = MemoryImage::new(shape(1), Domain::Linear, full)
        .unwrap()
        .reduced(level);
    let reference = reduced.read(reduced.shape().region()).unwrap();
    let distance = |samples: &[f32]| {
        samples
            .iter()
            .zip(&reference)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max)
    };
    // A box blur's width cannot scale exactly, so the view is close, not
    // equal. It is much closer than a view that did not blur at all.
    let unblurred = Pipeline::new(vec![Arc::new(Gain(2.0))])
        .over(Arc::new(source.reduced(level)))
        .unwrap();
    let unblurred = unblurred.read(unblurred.shape().region()).unwrap();
    assert!(
        distance(&shown) < 0.1,
        "the view is {} off",
        distance(&shown)
    );
    assert!(distance(&shown) * 3.0 < distance(&unblurred));

    // At level 0 nothing is left out.
    let exact = pipeline.over_level(source, 0).unwrap();
    assert!(exact.omitted.is_empty());
}

// ---- painted masks -----------------------------------------------------

#[test]
fn gradients_are_drawn_beneath_the_strokes() {
    use super::{GradientShape, MaskGradient};
    // Covered past x = 60, uncovered before x = 20, rising between.
    let linear = MaskGradient::linear([20.0, 0.0], [60.0, 0.0]);
    let mask = PaintedMask {
        gradients: vec![linear],
        strokes: vec![dab(80.0, 40.0, 5.0, StrokeMode::Subtract)],
        blur: 0.0,
    };
    let region = Region::new(0, 0, 100, 80);
    let drawn = mask.mask(region, 0).unwrap();
    let at = |x: usize, y: usize| drawn.values()[y * region.width + x];
    assert_eq!(at(5, 10), 0.0);
    assert_eq!(at(70, 10), 1.0);
    assert!(at(40, 10) > 0.3 && at(40, 10) < 0.7, "{}", at(40, 10));
    assert!(at(30, 10) < at(50, 10));
    assert_eq!(at(80, 40), 0.0, "the stroke erased part of the gradient");
    // The values are Seiza's for the same part, at the pixel's center.
    let part = linear.part();
    assert_eq!(at(40, 10), part.painted(0.0, part.coverage([40.5, 10.5])));

    // A radial gradient covers the inside of its ellipse; inverted, the
    // outside. One that subtracts at half strength lowers the mask to a
    // half inside it.
    let radial = MaskGradient::radial([50.0, 40.0], [30.0, 20.0]);
    let inside = PaintedMask {
        gradients: vec![radial],
        ..PaintedMask::default()
    };
    let drawn = inside.mask(region, 0).unwrap();
    let at = |x: usize, y: usize| drawn.values()[y * region.width + x];
    assert_eq!(at(50, 40), 1.0);
    assert_eq!(at(95, 40), 0.0);
    assert!(at(72, 40) > 0.0 && at(72, 40) < 1.0);
    let GradientShape::Radial { center, radii, .. } = radial.shape else {
        panic!("a radial gradient");
    };
    let outside = PaintedMask {
        gradients: vec![
            MaskGradient::linear([0.0, 0.0], [1.0, 0.0]),
            MaskGradient {
                shape: GradientShape::Radial {
                    center,
                    radii,
                    rotation: 0.0,
                    feather: 0.0,
                    inverted: false,
                },
                mode: StrokeMode::Subtract,
                opacity: 0.5,
            },
        ],
        ..PaintedMask::default()
    };
    let drawn = outside.mask(region, 0).unwrap();
    let at = |x: usize, y: usize| drawn.values()[y * region.width + x];
    assert_eq!(at(50, 40), 0.5);
    assert_eq!(at(95, 40), 1.0);
    // A mask with gradients is read back as written, and a mask without
    // them is written as before gradients existed.
    let json = serde_json::to_value(&outside).unwrap();
    assert_eq!(json["gradients"][0]["shape"], "linear");
    assert_eq!(json["gradients"][1]["shape"], "radial");
    assert_eq!(
        serde_json::from_value::<PaintedMask>(json).unwrap(),
        outside
    );
    let plain = serde_json::to_value(PaintedMask::default()).unwrap();
    assert!(plain.get("gradients").is_none());
}

#[test]
fn a_document_adds_changes_and_removes_a_mask_s_gradients() {
    use super::MaskGradient;
    let mut document = Document::new("gradients");
    let record = LayerRecord::new(
        "Ha",
        LayerSource::Band {
            band: "ha".to_string(),
        },
    );
    let layer = record.id;
    document.insert_layer(0, record).unwrap();
    let linear = MaskGradient::linear([0.0, 0.0], [100.0, 0.0]);
    // A gradient that subtracts has no mask to take away from.
    let subtract = MaskGradient {
        mode: StrokeMode::Subtract,
        ..linear
    };
    assert!(document.add_mask_gradient(layer, subtract).is_err());
    assert_eq!(document.mask_gradients(layer), None);
    assert_eq!(document.add_mask_gradient(layer, linear).unwrap(), 0);
    assert_eq!(document.add_mask_gradient(layer, subtract).unwrap(), 1);
    let radial = MaskGradient::radial([50.0, 50.0], [20.0, 10.0]);
    document.set_mask_gradient(layer, 1, radial).unwrap();
    assert_eq!(document.mask_gradients(layer).unwrap(), [linear, radial]);
    assert!(document.set_mask_gradient(layer, 2, radial).is_err());
    assert!(document.remove_mask_gradient(layer, 2).is_err());
    // A stroke undone leaves the gradients, and the mask.
    document
        .paint_layer_mask(layer, dab(10.0, 10.0, 4.0, StrokeMode::Add))
        .unwrap();
    assert!(document.remove_last_stroke(layer));
    assert_eq!(document.mask_gradients(layer).unwrap().len(), 2);
    // The mask goes with its last gradient.
    document.remove_mask_gradient(layer, 0).unwrap();
    document.remove_mask_gradient(layer, 0).unwrap();
    assert_eq!(document.mask_gradients(layer), None);
    assert!(document.layer_mut(layer).unwrap().mask.is_none());
    // A mask of gradients alone is described by its gradients.
    document
        .add_mask_gradient(layer, MaskGradient::linear([0.0, 0.0], [9.0, 0.0]))
        .unwrap();
    let mask = &document.layer_mut(layer).unwrap().mask.clone();
    assert_eq!(
        super::row_text::mask_words(&document, mask).as_deref(),
        Some("painted mask, 1 gradient")
    );
    document
        .paint_layer_mask(layer, dab(10.0, 10.0, 4.0, StrokeMode::Add))
        .unwrap();
    let mask = &document.layer_mut(layer).unwrap().mask.clone();
    assert_eq!(
        super::row_text::mask_words(&document, mask).as_deref(),
        Some("painted mask, 1 gradient and 1 stroke")
    );
    document.layer_mut(layer).unwrap().mask = None;
    // A layer limited to a range of brightness takes no gradient.
    document.layer_mut(layer).unwrap().mask = Some(MaskRecord::Range {
        low: 0.2,
        high: 0.8,
        feather: 0.1,
    });
    assert!(document.add_mask_gradient(layer, linear).is_err());
    assert!(document.add_mask_gradient(Uuid::new_v4(), linear).is_err());
}

#[test]
fn strokes_add_and_subtract_in_order() {
    let mask = PaintedMask {
        strokes: vec![
            dab(50.0, 40.0, 20.0, StrokeMode::Add),
            dab(50.0, 40.0, 6.0, StrokeMode::Subtract),
        ],
        blur: 0.0,
        gradients: Vec::new(),
    };
    let region = Region::new(20, 10, 60, 60);
    let drawn = mask.mask(region, 0).unwrap();
    let at = |x: usize, y: usize| drawn.values()[(y - region.y) * region.width + (x - region.x)];
    assert_eq!(at(50, 40), 0.0, "the centre was subtracted");
    assert_eq!(at(58, 40), 1.0, "inside the hard part of the first stroke");
    assert!(at(67, 40) > 0.0 && at(67, 40) < 1.0, "the feathered edge");
    assert_eq!(at(75, 40), 0.0, "outside the stroke");
    // The other order leaves the centre selected.
    let reversed = PaintedMask {
        strokes: mask.strokes.iter().rev().cloned().collect(),
        blur: 0.0,
        gradients: Vec::new(),
    };
    let drawn = reversed.mask(region, 0).unwrap();
    assert_eq!(
        drawn.values()[(40 - region.y) * region.width + (50 - region.x)],
        1.0
    );
}

#[test]
fn a_mask_drawn_for_a_region_matches_the_same_pixels_of_a_larger_one() {
    let mask = PaintedMask {
        strokes: vec![Stroke {
            points: vec![[10.0, 12.0], [90.0, 60.0], [140.0, 20.0]],
            radius: 9.0,
            hardness: 0.3,
            mode: StrokeMode::Add,
            opacity: None,
        }],
        blur: 0.0,
        gradients: Vec::new(),
    };
    let whole = mask.mask(Region::whole(WIDTH, HEIGHT), 0).unwrap();
    for region in regions() {
        let part = mask.mask(region, 0).unwrap();
        assert_eq!(part, whole.region(region).unwrap(), "{region:?}");
    }
}

#[test]
fn a_mask_at_a_reduced_level_covers_the_same_part_of_the_image() {
    let mask = PaintedMask {
        strokes: vec![dab(80.0, 48.0, 24.0, StrokeMode::Add)],
        blur: 0.0,
        gradients: Vec::new(),
    };
    let full = mask.mask(Region::whole(WIDTH, HEIGHT), 0).unwrap();
    let reduced = mask.mask(Region::whole(WIDTH / 4, HEIGHT / 4), 2).unwrap();
    assert!((full.coverage() - reduced.coverage()).abs() < 0.005);
}

#[test]
fn a_masked_step_changes_only_what_the_mask_selects() {
    let source = image(3);
    let mask = Arc::new(PaintedMask {
        strokes: vec![dab(60.0, 50.0, 15.0, StrokeMode::Add)],
        blur: 0.0,
        gradients: Vec::new(),
    });
    let masked: Arc<dyn Step> = Arc::new(Masked::new(Arc::new(Gain(3.0)), mask));
    let reader = Pipeline::new(vec![masked]).over(source.clone()).unwrap();
    assert_eq!(worst_mismatch(reader.as_ref()), 0.0);

    let before = source.read(shape(3).region()).unwrap();
    let after = reader.read(shape(3).region()).unwrap();
    let sample = |samples: &[f32], x: usize, y: usize| samples[(y * WIDTH + x) * 3];
    assert_eq!(sample(&after, 60, 50), 3.0 * sample(&before, 60, 50));
    assert_eq!(sample(&after, 100, 50), sample(&before, 100, 50));
}

// ---- heal --------------------------------------------------------------

#[test]
fn healing_removes_a_blemish_and_meets_the_surroundings() {
    // A sloped background with one bright blemish.
    let (blemish_x, blemish_y) = (70usize, 40usize);
    let background = |x: usize| 1.0 + 0.01 * x as f32;
    let samples: Vec<f32> = (0..WIDTH * HEIGHT)
        .map(|pixel| {
            let (x, y) = (pixel % WIDTH, pixel / WIDTH);
            // Smaller than the brush's fully covered core, which is 4 pixels.
            let near = x.abs_diff(blemish_x) <= 2 && y.abs_diff(blemish_y) <= 2;
            background(x) + if near { 5.0 } else { 0.0 }
        })
        .collect();
    let source = Arc::new(MemoryImage::new(shape(1), Domain::Linear, samples).unwrap());

    // Copy from 30 pixels to the right, where the background is 0.3 higher.
    let stroke = dab(blemish_x as f32, blemish_y as f32, 8.0, StrokeMode::Add);
    let heal = Heal::resolve(source.as_ref(), stroke, [30, 0]).unwrap();
    assert!((heal.shift()[0] + 0.3).abs() < 1e-3, "{:?}", heal.shift());
    assert_eq!(heal.padding(), 30);

    let reader = Pipeline::new(vec![Arc::new(heal)]).over(source).unwrap();
    let healed = reader.read(shape(1).region()).unwrap();
    for y in blemish_y - 2..=blemish_y + 2 {
        for x in blemish_x - 2..=blemish_x + 2 {
            let value = healed[y * WIDTH + x];
            assert!(
                (value - background(x)).abs() < 1e-3,
                "({x}, {y}) is {value}"
            );
        }
    }
    // A crop that holds the stroke heals exactly as the whole image does.
    assert_eq!(worst_mismatch(reader.as_ref()), 0.0);
}

#[test]
fn healing_from_outside_the_image_leaves_the_pixels_alone() {
    let source = image(1);
    let stroke = dab(5.0, 5.0, 4.0, StrokeMode::Add);
    let heal = Heal::resolve(source.as_ref(), stroke, [-40, 0]).unwrap();
    let reader = Pipeline::new(vec![Arc::new(heal)])
        .over(source.clone())
        .unwrap();
    let whole = shape(1).region();
    assert_eq!(reader.read(whole).unwrap(), source.read(whole).unwrap());
}

// ---- file layers -------------------------------------------------------

fn stamp_of(content: &[u8]) -> (tempfile::TempDir, std::path::PathBuf, FileStamp) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("Iris.edit.tif");
    std::fs::write(&path, content).unwrap();
    let stamp = FileStamp::of(&path).unwrap();
    (folder, path, stamp)
}

#[test]
fn a_stamp_tells_an_edit_from_a_file_that_was_only_rewritten() {
    let (_folder, path, stamp) = stamp_of(b"as Studio wrote it");
    assert_eq!(
        size_and_time(&path).unwrap(),
        (stamp.bytes, stamp.modified_nanos)
    );
    // Saved again with the same content: a new time, and the same hash.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(later).unwrap();
    let touched = FileStamp::of(&path).unwrap();
    assert_ne!(touched.modified_nanos, stamp.modified_nanos);
    assert_eq!(touched.sha256, stamp.sha256);
    // A real edit.
    std::fs::write(&path, b"corrected in an editor").unwrap();
    assert_ne!(FileStamp::of(&path).unwrap().sha256, stamp.sha256);
}

#[test]
fn a_missing_file_is_an_error_that_names_the_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("gone.tif");
    let error = FileStamp::of(&path).unwrap_err();
    assert!(error.to_string().contains("gone.tif"), "{error}");
}

#[test]
fn a_file_layer_is_kept_in_the_document_and_drawn_as_a_layer_of_its_own() {
    let (_folder, path, stamp) = stamp_of(b"a retouched picture");
    let mut document = Document::new("Iris");
    document
        .insert_layer(
            usize::MAX,
            LayerRecord::new(
                "Ha",
                LayerSource::Band {
                    band: "ha".to_string(),
                },
            ),
        )
        .unwrap();
    let file = LayerFile {
        name: "Iris.Edit.TIF".to_string(),
        stamp: stamp.clone(),
        follows: Some(path.clone()),
        origin: None,
    };
    // The picture's own copy is named by its content, with the extension
    // that says how to read it.
    assert_eq!(file.stored_name(), format!("{}.tif", stamp.sha256));
    assert_eq!(stored_file_name("abc", "no extension"), "abc");
    assert_eq!(stored_file_name("abc", "odd.t/f"), "abc");
    assert_eq!(
        layer_files_folder(std::path::Path::new("/pictures/Iris.json")),
        std::path::Path::new("/pictures/Iris.files")
    );
    let id = document.add_file_layer("Retouched", file.clone());
    // On top of every layer, and a layer with pixels of its own.
    let top = document.layers().last().unwrap();
    assert_eq!(top.id, id);
    assert!(top.source.shows_pixels());
    assert!(!top.source.is_adjustment());
    assert_eq!(top.source.file(), Some(&file));
    // As the document is written.
    let written: serde_json::Value = serde_json::from_str(&document.to_json()).unwrap();
    let layer = written["stages"][StageKind::Combine as usize]["layers"][1].clone();
    assert_eq!(layer["source"]["from"], "file");
    assert_eq!(layer["source"]["file"]["name"], "Iris.Edit.TIF");
    assert_eq!(layer["source"]["file"]["stamp"]["sha256"], stamp.sha256);
    assert_eq!(
        layer["source"]["file"]["follows"],
        path.to_string_lossy().as_ref()
    );
    let loaded = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(loaded, document);
    // The final picture draws it as a layer above the band, blended and
    // masked as the layer says.
    let planned = plan(&document, &Place::Final.view());
    assert!(
        matches!(
            planned.stack.as_slice(),
            [StackEntry::Band { .. }, StackEntry::Made { layer, clip: None }] if *layer == id
        ),
        "{:?}",
        planned.stack
    );
    // A new save of the followed file is a new content; the same one is not.
    assert!(!document.set_layer_file_stamp(id, stamp.clone()));
    std::fs::write(&path, b"retouched again").unwrap();
    let again = FileStamp::of(&path).unwrap();
    assert!(document.set_layer_file_stamp(id, again.clone()));
    assert_eq!(document.file_layers().next().unwrap().1.stamp, again);
    // A layer that is not a file layer has no file to record.
    let band = document.layers()[0].id;
    assert!(!document.set_layer_file_stamp(band, again));
    // Brought to another computer, the layer shows the picture's own copy.
    document.stop_following_files();
    assert_eq!(document.file_layers().next().unwrap().1.follows, None);
    let written: serde_json::Value = serde_json::from_str(&document.to_json()).unwrap();
    assert!(
        written["stages"][StageKind::Combine as usize]["layers"][1]["source"]["file"]
            .get("follows")
            .is_none()
    );
    // A file of the whole frame has no place of its own to record.
    assert!(
        written["stages"][StageKind::Combine as usize]["layers"][1]["source"]["file"]
            .get("origin")
            .is_none()
    );
    // A file that is the picture's crop keeps where it was placed.
    assert!(document.set_layer_file_origin(id, Some([42, 45])));
    assert!(!document.set_layer_file_origin(id, Some([42, 45])));
    assert!(!document.set_layer_file_origin(band, Some([42, 45])));
    let loaded = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(
        loaded.file_layers().next().unwrap().1.origin,
        Some([42, 45])
    );
}

#[test]
fn a_document_from_before_file_layers_still_loads() {
    // As a build before file layers wrote it: no layer names a file, and
    // the Finish stage's junction reads Studio's own result.
    let mut written: serde_json::Value =
        serde_json::from_str(&Document::new("Iris").to_json()).unwrap();
    written["stages"][StageKind::Finish as usize]["junction"] =
        serde_json::json!({ "state": "computed" });
    let loaded = Document::from_json(&written.to_string()).unwrap();
    assert_eq!(loaded.file_layers().count(), 0);
    assert_eq!(loaded, Document::new("Iris"));
    // And one with no junction at all.
    written["stages"][StageKind::Finish as usize]
        .as_object_mut()
        .unwrap()
        .remove("junction");
    assert!(Document::from_json(&written.to_string()).is_ok());
}

#[test]
fn a_layer_color_says_which_spaces_lack_it() {
    use seiza_compose::space::OutputSpace::{AdobeRgb, DisplayP3, Rec2020, Srgb};
    let red = [1.0, 0.0, 0.0];
    // Rec. 2020's red is outside Display P3, Adobe RGB and sRGB, inside its
    // own space.
    assert!(outside_gamut(red, DisplayP3));
    assert!(outside_gamut(red, AdobeRgb));
    assert!(outside_gamut(red, Srgb));
    assert!(!outside_gamut(red, Rec2020));
    // Gray is inside every space, and a pale red inside sRGB too.
    assert!(!outside_gamut([0.5; 3], Srgb));
    assert!(!outside_gamut(color_from_hue(0.0, 0.5, 1.0), Srgb));
}

#[test]
fn a_layer_color_brought_inside_a_space_looks_as_the_screen_showed_it() {
    use seiza_compose::space::OutputSpace::{DisplayP3, Srgb};
    use seiza_compose::space::WorkingSpace;
    let red = [1.0, 0.0, 0.0];
    for (space, screen) in [
        (DisplayP3, WorkingSpace::DisplayP3),
        (Srgb, WorkingSpace::Srgb),
    ] {
        let inside = within_gamut(red, space);
        assert!(!outside_gamut(inside, space), "{inside:?} in {space:?}");
        // A screen in `space` shows the color brought inside as it showed
        // the color itself.
        let shown = WorkingSpace::Rec2020.map_to_display(red, screen);
        let shown_inside = WorkingSpace::Rec2020.map_to_display(inside, screen);
        for (a, b) in shown.iter().zip(shown_inside) {
            assert!(
                (a - b).abs() < 2e-3,
                "{shown:?} and {shown_inside:?} in {space:?}"
            );
        }
        // Still red, and less saturated.
        let (hue, saturation, _) = hue_of(inside);
        assert!(hue < 15.0 || hue > 345.0, "{hue}");
        assert!(saturation < 1.0);
    }
    // A color inside stays as it is.
    assert_eq!(within_gamut([0.6, 0.5, 0.4], Srgb), [0.6, 0.5, 0.4]);
}

#[test]
fn a_document_from_before_format_2_has_its_colors_carried_into_rec_2020() {
    let mut document = Document::new("Iris");
    let layers = [
        // Red's own primary: Rec. 2020's red from now on.
        band_layer(
            "red",
            0.0,
            1.0,
            BlendMode::Add,
            seiza_compose::space::OutputSpace::Rec2020,
        ),
        // A line's red, and red shown in green: Display P3's colors,
        // carried over.
        band_layer(
            "ha",
            0.0,
            1.0,
            BlendMode::Add,
            seiza_compose::space::OutputSpace::Rec2020,
        ),
        band_layer(
            "red",
            120.0,
            1.0,
            BlendMode::Add,
            seiza_compose::space::OutputSpace::Rec2020,
        ),
        band_layer(
            "luminance",
            0.0,
            0.0,
            BlendMode::Luminance,
            seiza_compose::space::OutputSpace::Rec2020,
        ),
    ];
    for (index, layer) in layers.into_iter().enumerate() {
        document.insert_layer(index, layer).unwrap();
    }
    let mut written: serde_json::Value = serde_json::from_str(&document.to_json()).unwrap();
    written["version"] = serde_json::json!(1);
    let read = Document::from_json(&written.to_string()).unwrap();
    assert_eq!(read.version, DOCUMENT_VERSION);
    assert!(read.upgraded.0);
    let colors: Vec<[f32; 3]> = read
        .layers()
        .iter()
        .map(|layer| layer.color.unwrap())
        .collect();
    let near = |got: [f32; 3], want: [f32; 3]| {
        assert!(
            (0..3).all(|channel| (got[channel] - want[channel]).abs() < 2e-3),
            "{got:?} is not {want:?}"
        );
    };
    near(colors[0], [1.0, 0.0, 0.0]);
    // Display P3's red is a hair beyond Rec. 2020's: its blue below zero is
    // clipped, as rendering always clipped it.
    near(colors[1], [0.7539, 0.0457, 0.0]);
    near(colors[2], [0.1986, 0.9418, 0.0176]);
    // Gray stays gray.
    near(colors[3], [1.0, 1.0, 1.0]);
    // Read again, it is not carried a second time.
    let again = Document::from_json(&read.to_json()).unwrap();
    assert!(!again.upgraded.0);
    assert_eq!(again.layers(), read.layers());
    // A document of this build's format is read as it is.
    assert_eq!(
        Document::from_json(&document.to_json()).unwrap().layers(),
        document.layers()
    );
}

#[test]
fn a_picture_edited_in_another_app_becomes_a_file_layer_on_top() {
    let (_folder, path, edited) = stamp_of(b"corrected in an editor");
    let exported = FileStamp {
        bytes: 18,
        modified_nanos: 1,
        sha256: "00".repeat(32),
    };
    let mut document = Document::new("Iris");
    document
        .insert_layer(
            usize::MAX,
            LayerRecord::new(
                "Ha",
                LayerSource::Band {
                    band: "ha".to_string(),
                },
            ),
        )
        .unwrap();
    let mut written: serde_json::Value = serde_json::from_str(&document.to_json()).unwrap();
    // The edited junction, as a build before file layers wrote it.
    written["stages"][StageKind::Finish as usize]["junction"] = serde_json::json!({
        "state": "edited",
        "path": path,
        "exported": exported,
        "edited": edited,
        "upstream": "0123456789abcdef",
    });
    let loaded = Document::from_json(&written.to_string()).unwrap();
    // The junction reads Studio's own result, and the edit is the top layer.
    assert_eq!(
        loaded.stage(StageKind::Finish).junction,
        Junction::default()
    );
    let (layer, file) = loaded.file_layers().next().expect("a file layer");
    assert_eq!(layer.id, loaded.layers().last().unwrap().id);
    assert_eq!(layer.name, EDITED_LAYER_NAME);
    assert!(layer.visible);
    assert_eq!((layer.opacity, layer.blend), (1.0, BlendMode::Normal));
    assert_eq!(file.name, "Iris.edit.tif");
    assert_eq!(file.stamp, edited);
    assert_eq!(file.follows.as_deref(), Some(path.as_path()));
    // It draws: the final picture's stack ends with it.
    let planned = plan(&loaded, &Place::Final.view());
    assert!(
        matches!(planned.stack.last(), Some(StackEntry::Made { layer: made, .. }) if *made == layer.id),
        "{:?}",
        planned.stack
    );
    // Opened twice, it is the same layer, so Undo's copies of the old
    // document agree with the one open.
    let again = Document::from_json(&written.to_string()).unwrap();
    assert_eq!(again, loaded);
    // Saved and opened again, there is still one layer.
    let saved = Document::from_json(&loaded.to_json()).unwrap();
    assert_eq!(saved.file_layers().count(), 1);
    assert_eq!(saved, loaded);

    // A file written for an editor and never saved there held Studio's own
    // picture: it leaves no layer.
    written["stages"][StageKind::Finish as usize]["junction"] = serde_json::json!({
        "state": "exported",
        "path": path,
        "exported": exported,
        "upstream": "0123456789abcdef",
    });
    let waiting = Document::from_json(&written.to_string()).unwrap();
    assert_eq!(waiting.file_layers().count(), 0);
    assert_eq!(
        waiting.stage(StageKind::Finish).junction,
        Junction::default()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_editor_command_names_the_application_and_the_file() {
    let file = std::path::Path::new("/tmp/linear.tif");
    let command = open_in_editor_command(Some("Adobe Photoshop 2026".as_ref()), file);
    let arguments: Vec<_> = command.get_args().collect();
    assert_eq!(command.get_program(), "open");
    assert_eq!(arguments, ["-a", "Adobe Photoshop 2026", "/tmp/linear.tif"]);
    // An application chosen in Settings is the path of its bundle.
    let app = "/Applications/PixInsight/PixInsight.app";
    let command = open_in_editor_command(Some(app.as_ref()), file);
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        ["-a", app, "/tmp/linear.tif"]
    );
    let command = open_in_editor_command(None, file);
    assert_eq!(command.get_args().collect::<Vec<_>>(), ["/tmp/linear.tif"]);
}

// ---- documents ---------------------------------------------------------

fn operation(name: &str, accepts: Accepts) -> StepRecord {
    StepRecord::new(StepKind::Operation {
        operation: name.to_string(),
        accepts,
        settings: serde_json::json!({ "amount": 0.35 }),
    })
}

#[test]
fn a_document_has_every_stage_in_order_and_survives_a_round_trip() {
    let mut document = Document::new("M31, attempt 2");
    let kinds: Vec<StageKind> = document.stages().iter().map(|stage| stage.kind).collect();
    assert_eq!(kinds, StageKind::ALL);

    document
        .insert_step(
            StageKind::Linear,
            0,
            operation("Deconvolution", Accepts::Linear),
        )
        .unwrap();
    let mut curves = operation("Curves", Accepts::Display);
    curves.mask = Some(MaskRecord::Painted(PaintedMask {
        strokes: vec![dab(10.0, 10.0, 5.0, StrokeMode::Add)],
        blur: 0.0,
        gradients: Vec::new(),
    }));
    let heal_step = StepRecord::new(StepKind::Heal {
        matched: None,
        stroke: dab(40.0, 40.0, 6.0, StrokeMode::Add),
        offset: [12, -3],
        shift: vec![0.01, 0.0, -0.02],
    });
    let heal = heal_step.id;
    // A step is not added to the Finish stage: a step on the picture is a
    // layer.
    assert!(document
        .insert_step(StageKind::Finish, 0, curves.clone())
        .is_err());
    // A document an earlier build wrote has Finish steps. Opened, they are
    // adjustment layers on top of the stack, in order, the heal lowest;
    // opened once more, nothing changes.
    let loaded =
        Document::from_json(&written_with_finish_steps(&document, &[heal_step, curves])).unwrap();
    assert!(loaded.stage(StageKind::Finish).steps.is_empty());
    let names: Vec<&str> = loaded
        .layers()
        .iter()
        .map(|layer| layer.name.as_str())
        .collect();
    assert_eq!(names, ["Heal", "Curves"]);
    assert!(matches!(
        loaded.layers()[1].mask,
        Some(MaskRecord::Painted(_))
    ));
    assert_eq!(Document::from_json(&loaded.to_json()).unwrap(), loaded);
    // An adjustment layer's step is found as any step, and goes with its
    // layer.
    let mut document = loaded;
    assert!(document.step(heal).is_some());
    assert!(document.remove_step(heal).is_some());
    assert_eq!(document.layers().len(), 1);
    assert!(document.remove_step(heal).is_none());
}

#[test]
fn a_stroke_s_strength_is_kept_and_a_stroke_without_one_reads_as_before() {
    let painted = Stroke {
        opacity: Some(0.4),
        ..dab(10.0, 10.0, 4.0, StrokeMode::Add)
    };
    let text = serde_json::to_string(&painted).unwrap();
    assert_eq!(serde_json::from_str::<Stroke>(&text).unwrap(), painted);
    // A stroke saved before strokes had a strength has none.
    let older = serde_json::to_string(&dab(10.0, 10.0, 4.0, StrokeMode::Add)).unwrap();
    assert!(!older.contains("opacity"));
    assert_eq!(
        serde_json::from_str::<Stroke>(&older).unwrap().opacity,
        None
    );
}

#[test]
fn a_heal_keeps_what_it_adds_along_its_stroke() {
    use seiza_compose::heal::{HealMatch, KNOTS};
    let mut fitted = HealMatch::level([0.0; 3]);
    fitted.origin = [10.0, 20.0];
    fitted.axis = [0.6, 0.8];
    fitted.length = 126.0;
    fitted.half_width = 9.0;
    for (knot, value) in fitted.sides[1].iter_mut().enumerate() {
        *value = [knot as f32 * 0.01, 0.5, -0.25];
    }
    let surface = HealSurface::from(&fitted);
    assert_eq!(surface.left.len(), KNOTS);
    assert_eq!(surface.to_match(), fitted);
    // A surface with fewer values per side is read along the same line.
    let coarse = HealSurface {
        left: vec![[0.0; 3], [1.0; 3]],
        right: vec![[2.0; 3]],
        ..surface.clone()
    };
    let read = coarse.to_match();
    assert!((read.sides[0][21][0] - 21.0 / 63.0).abs() < 1e-6);
    assert_eq!(read.sides[1][40], [2.0; 3]);

    // The document stores it, and a heal saved without one still opens.
    let mut document = Document::new("test");
    let heal = StepRecord::new(StepKind::Heal {
        matched: Some(surface.clone()),
        stroke: dab(40.0, 40.0, 6.0, StrokeMode::Add),
        offset: [12, -3],
        shift: Vec::new(),
    });
    let id = heal.id;
    document.insert_step(StageKind::Linear, 0, heal).unwrap();
    let saved = document.to_json();
    assert_eq!(Document::from_json(&saved).unwrap(), document);
    let mut older: serde_json::Value = serde_json::from_str(&saved).unwrap();
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                fields.remove("matched");
                fields.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut older);
    let opened = Document::from_json(&older.to_string()).unwrap();
    assert!(matches!(
        opened.step(id).unwrap().1.kind,
        StepKind::Heal { matched: None, .. }
    ));
    // Setting a heal's source replaces its shift and its match.
    assert!(document.set_heal(id, [-5, 7], None));
    assert!(matches!(
        &document.step(id).unwrap().1.kind,
        StepKind::Heal { offset: [-5, 7], matched: None, shift, .. } if shift.is_empty()
    ));
}

#[test]
fn a_step_is_refused_in_a_stage_whose_samples_it_does_not_work_on() {
    let mut document = Document::new("test");
    let refused = document.insert_step(StageKind::Linear, 0, operation("Curves", Accepts::Display));
    assert!(matches!(refused, Err(StudioError::Domain(_))));

    let heal = StepRecord::new(StepKind::Heal {
        matched: None,
        stroke: dab(1.0, 1.0, 2.0, StrokeMode::Add),
        offset: [4, 0],
        shift: vec![0.0],
    });
    let refused = document.insert_step(StageKind::Export, 0, heal.clone());
    assert!(matches!(refused, Err(StudioError::Document(_))));
    assert!(document.insert_step(StageKind::Linear, 0, heal).is_ok());
}

#[test]
fn a_document_from_a_newer_build_or_with_broken_stages_is_refused() {
    let document = Document::new("test");
    let newer = document.to_json().replace(
        &format!("\"version\": {DOCUMENT_VERSION}"),
        "\"version\": 99",
    );
    let error = Document::from_json(&newer).unwrap_err();
    assert!(error.to_string().contains("newer version"), "{error}");

    let mut value: serde_json::Value = serde_json::from_str(&document.to_json()).unwrap();
    value["stages"].as_array_mut().unwrap().swap(0, 1);
    let error = Document::from_json(&value.to_string()).unwrap_err();
    assert!(error.to_string().contains("out of order"), "{error}");
}

#[test]
fn a_stage_is_spelled_as_a_word() {
    for stage in StageKind::ALL {
        assert_eq!(stage.to_string().parse::<StageKind>().unwrap(), stage);
        assert_eq!(
            serde_json::to_string(&stage).unwrap(),
            format!("\"{stage}\"")
        );
    }
    assert!("develop".parse::<StageKind>().is_err());
    assert_eq!(StageKind::Stretch.works_on(), Domain::Linear);
    assert_eq!(StageKind::Combine.works_on(), Domain::Display);
}

/// A layer's own steps are put in another order by a drop beside one of
/// them: above its row is after it in the order the steps run.
#[test]
fn a_layer_s_own_steps_are_reordered_by_a_drop_beside_one() {
    let mut document = Document::new("RGB");
    for name in ["Stars", "Nebula"] {
        let layer = LayerRecord::new(
            name,
            LayerSource::Band {
                band: name.to_string(),
            },
        );
        document.insert_layer(usize::MAX, layer).unwrap();
    }
    let stars = document.layers()[0].id;
    let nebula = document.layers()[1].id;
    for (layer, name) in [
        (stars, "Exposure"),
        (stars, "Saturation"),
        (stars, "Curves"),
        (nebula, "Curves"),
    ] {
        document
            .insert_layer_step(layer, operation(name, Accepts::Display))
            .unwrap();
    }
    let [exposure, saturation, curves] = [0, 1, 2].map(|at| document.layers()[0].steps[at].id);
    let other = document.layers()[1].steps[0].id;
    let order = |document: &Document| -> Vec<Uuid> {
        document.layers()[0]
            .steps
            .iter()
            .map(|step| step.id)
            .collect()
    };
    assert_eq!(order(&document), [exposure, saturation, curves]);
    // Saturation dropped below Exposure's row runs before it.
    assert!(document.move_layer_step_beside(saturation, exposure, false));
    assert_eq!(order(&document), [saturation, exposure, curves]);
    // Dropped above Curves' row it runs last.
    assert!(document.move_layer_step_beside(saturation, curves, true));
    assert_eq!(order(&document), [exposure, curves, saturation]);
    // A drop where the step already is, on itself, or beside another
    // layer's step changes nothing.
    assert_eq!(
        document.layer_step_drop_index(saturation, curves, true),
        None
    );
    assert_eq!(
        document.layer_step_drop_index(curves, saturation, false),
        None
    );
    assert!(!document.move_layer_step_beside(saturation, saturation, true));
    assert!(!document.move_layer_step_beside(saturation, other, true));
    assert_eq!(order(&document), [exposure, curves, saturation]);
}

#[test]
fn combine_holds_layers_with_their_own_steps_and_order() {
    let mut document = Document::new("SHO");
    for band in ["SII", "Ha", "OIII"] {
        let layer = LayerRecord::new(
            band,
            LayerSource::Band {
                band: band.to_string(),
            },
        );
        document.insert_layer(usize::MAX, layer).unwrap();
    }
    let names = |document: &Document| -> Vec<String> {
        document
            .layers()
            .iter()
            .map(|layer| layer.name.clone())
            .collect()
    };
    assert_eq!(names(&document), ["SII", "Ha", "OIII"]);

    // An adjustment to one layer alone.
    let ha = document.layers()[1].id;
    document
        .insert_layer_step(ha, operation("Curves", Accepts::Display))
        .unwrap();
    let refused = document.insert_layer_step(ha, operation("Deconvolution", Accepts::Linear));
    assert!(matches!(refused, Err(StudioError::Domain(_))));
    assert_eq!(document.layers()[1].steps.len(), 1);
    assert!(document.stage(StageKind::Finish).steps.is_empty());

    let layer = document.layer_mut(ha).unwrap();
    layer.blend = BlendMode::Screen;
    layer.opacity = 0.6;
    layer.color = Some([1.0, 0.2, 0.1]);

    assert!(document.move_layer(ha, 0));
    assert_eq!(names(&document), ["Ha", "SII", "OIII"]);

    // A layer made from an earlier step's result, kept as it was.
    let stars = LayerRecord::new(
        "Stars",
        LayerSource::Step {
            step: Uuid::new_v4(),
            frozen: true,
        },
    );
    document.insert_layer(usize::MAX, stars).unwrap();
    let mut faint = LayerRecord::new("x", LayerSource::Band { band: "L".into() });
    faint.opacity = 1.5;
    assert!(matches!(
        document.insert_layer(0, faint),
        Err(StudioError::Document(_))
    ));

    let loaded = Document::from_json(&document.to_json()).unwrap();
    assert_eq!(loaded, document);
    assert_eq!(loaded.layers()[0].blend, BlendMode::Screen);
    assert!(document.remove_layer(ha).is_some());
    assert_eq!(document.layers().len(), 3);
}

#[test]
fn a_blend_mode_is_spelled_as_a_word() {
    for mode in BlendMode::ALL {
        assert_eq!(mode.to_string().parse::<BlendMode>().unwrap(), mode);
        assert_eq!(serde_json::to_string(&mode).unwrap(), format!("\"{mode}\""));
    }
    assert!("dissolve".parse::<BlendMode>().is_err());
    // A menu shows a mode's words with a space; a file has a hyphen. A
    // command may use either.
    assert_eq!(BlendMode::SoftLight.to_string(), "soft-light");
    assert_eq!(BlendMode::SoftLight.label(), "soft light");
    assert_eq!(
        "soft light".parse::<BlendMode>().unwrap(),
        BlendMode::SoftLight
    );
    assert_eq!(BlendMode::Overlay.label(), "overlay");
}

#[test]
fn a_step_is_edited_in_place() {
    let mut document = Document::new("test");
    let edited = operation("Deconvolution", Accepts::Linear);
    let id = edited.id;
    document.insert_step(StageKind::Linear, 0, edited).unwrap();
    let source = operation("Register", Accepts::Linear);
    let source_id = source.id;
    document.insert_step(StageKind::Sources, 0, source).unwrap();

    assert!(document.set_step_settings(id, serde_json::json!({ "amount": 0.8 })));
    document
        .paint_step_mask(id, dab(5.0, 5.0, 3.0, StrokeMode::Add))
        .unwrap();
    document
        .paint_step_mask(id, dab(9.0, 5.0, 3.0, StrokeMode::Subtract))
        .unwrap();
    assert!(document.set_step_enabled(id, false));

    let (stage, step) = document.step(id).unwrap();
    assert_eq!(stage, StageKind::Linear);
    assert!(!step.enabled);
    let StepKind::Operation { settings, .. } = &step.kind else {
        panic!("the step changed kind");
    };
    assert_eq!(settings["amount"], 0.8);
    let Some(MaskRecord::Painted(mask)) = &step.mask else {
        panic!("the step has no painted mask");
    };
    assert_eq!(mask.strokes.len(), 2);

    // Sources allows no manual edits, and an unknown step is refused.
    let refused = document.paint_step_mask(source_id, dab(1.0, 1.0, 1.0, StrokeMode::Add));
    assert!(matches!(refused, Err(StudioError::Document(_))));
    assert!(!document.set_step_settings(Uuid::new_v4(), serde_json::Value::Null));
    assert!(document
        .paint_step_mask(Uuid::new_v4(), dab(1.0, 1.0, 1.0, StrokeMode::Add))
        .is_err());
}

#[test]
fn a_blurred_mask_keeps_its_core_and_softens_its_edge() {
    let sharp = PaintedMask {
        strokes: vec![dab(50.0, 40.0, 20.0, StrokeMode::Add)],
        blur: 0.0,
        gradients: Vec::new(),
    };
    let soft = PaintedMask {
        blur: 10.0,
        gradients: Vec::new(),
        ..sharp.clone()
    };
    let region = Region::new(0, 0, 100, 80);
    let at = |mask: &PaintedMask, x: usize| mask.mask(region, 0).unwrap().values()[40 * 100 + x];
    // The fully covered core is the same.
    assert_eq!(at(&sharp, 50), 1.0);
    assert_eq!(at(&soft, 50), 1.0);
    // Past the sharp stroke's edge, the blurred one still reaches.
    assert_eq!(at(&sharp, 72), 0.0);
    assert!(at(&soft, 72) > 0.0);
}

#[test]
fn the_newest_stroke_of_a_mask_is_removed_and_an_empty_mask_goes() {
    let mut document = Document::new("strokes");
    let layer = LayerRecord::new(
        "Ha",
        LayerSource::Band {
            band: "ha".to_string(),
        },
    );
    let id = layer.id;
    document.insert_layer(0, layer).unwrap();
    document
        .paint_layer_mask(id, dab(10.0, 10.0, 4.0, StrokeMode::Add))
        .unwrap();
    document
        .paint_layer_mask(id, dab(20.0, 10.0, 4.0, StrokeMode::Subtract))
        .unwrap();
    assert!(document.set_mask_blur(id, 3.0));
    assert!(document.remove_last_stroke(id));
    let Some(MaskRecord::Painted(mask)) = &document.layers()[0].mask else {
        panic!("the mask keeps its first stroke");
    };
    assert_eq!((mask.strokes.len(), mask.blur), (1, 3.0));
    assert!(document.remove_last_stroke(id));
    assert!(document.layers()[0].mask.is_none());
    assert!(!document.remove_last_stroke(id));

    // A crop drawn from any corner, inside the image, and none when tiny.
    assert_eq!(
        CropRecord::from_corners([90.0, 70.0], [-5.0, 10.0], (80, 60)),
        Some(CropRecord::Region {
            x: 0,
            y: 10,
            width: 80,
            height: 50,
            angle: 0.0,
        })
    );
    assert_eq!(
        CropRecord::from_corners([1.0, 1.0], [4.0, 30.0], (80, 60)),
        None
    );
}

#[test]
fn erasing_where_there_is_no_mask_is_refused_and_leaves_the_layer_whole() {
    let mut document = Document::new("erase");
    let layer = LayerRecord::new(
        "Ha",
        LayerSource::Band {
            band: "ha".to_string(),
        },
    );
    let id = layer.id;
    document.insert_layer(0, layer).unwrap();
    assert!(document
        .paint_layer_mask(id, dab(10.0, 10.0, 4.0, StrokeMode::Subtract))
        .is_err());
    assert!(document.layers()[0].mask.is_none());
    assert_eq!(document.stroke_count(id), 0);
    document
        .paint_layer_mask(id, dab(10.0, 10.0, 4.0, StrokeMode::Add))
        .unwrap();
    document
        .paint_layer_mask(id, dab(12.0, 10.0, 2.0, StrokeMode::Subtract))
        .unwrap();
    assert_eq!(document.stroke_count(id), 2);
}

/// A new RGB picture's red, green and blue layers take Rec. 2020's pure
/// primaries; with new layers set to the picture's Color space, that space's
/// primaries, which stay inside it and add up to white.
#[test]
fn new_red_green_and_blue_layers_take_the_primaries_of_their_range() {
    use seiza_compose::space::OutputSpace;
    // Other tests run at the same time, so the program's range is read,
    // not changed. Unless a person chooses otherwise, new red, green and
    // blue layers get Rec. 2020's pure primaries.
    let rgb = PALETTES
        .iter()
        .find(|palette| palette.name == "RGB")
        .unwrap();
    let mut document = Document::new("M 31");
    assert_eq!(document.new_layer_space(), OutputSpace::Rec2020);
    document.apply_palette(rgb);
    let colors: Vec<[f32; 3]> = document
        .layers()
        .iter()
        .filter_map(|layer| layer.color)
        .collect();
    assert_eq!(colors.len(), 3);
    for at in 0..3 {
        let pure = |color: &[f32; 3]| {
            (0..3).all(|channel| {
                let want = if channel == at { 1.0 } else { 0.0 };
                (color[channel] - want).abs() < 1e-4
            })
        };
        assert!(colors.iter().any(pure), "{colors:?}");
    }
    assert!(colors
        .iter()
        .all(|color| outside_gamut(*color, OutputSpace::DisplayP3)));
    let names: Vec<&str> = document
        .layers()
        .iter()
        .map(|layer| layer.name.as_str())
        .collect();
    assert!(names.contains(&"R as red"), "{names:?}");
    // Display P3's primaries stay inside Display P3 and add up to white.
    let p3: Vec<[f32; 3]> = ["red", "green", "blue"]
        .iter()
        .enumerate()
        .map(|(at, band)| {
            band_layer(
                band,
                120.0 * at as f32,
                1.0,
                BlendMode::Add,
                OutputSpace::DisplayP3,
            )
            .color
            .unwrap()
        })
        .collect();
    for channel in 0..3 {
        let sum: f32 = p3.iter().map(|color| color[channel]).sum();
        assert!((sum - 1.0).abs() < 1e-4, "{p3:?}");
    }
    assert!(p3
        .iter()
        .all(|color| !outside_gamut(*color, OutputSpace::DisplayP3)));
}
