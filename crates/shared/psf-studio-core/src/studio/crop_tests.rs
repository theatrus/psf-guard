use super::crop::{crop_limit, turned, CropFrame, CropGrip, CropHandle, MIN_CROP};
use super::document::{CropRecord, Document};

/// A picture 600 by 400 whose inputs cover all but a margin.
const LIMIT: [f64; 4] = [10.0, 20.0, 590.0, 380.0];
const ANGLES: [f64; 9] = [0.0, 3.5, -12.0, 30.0, 45.0, -45.0, 90.0, 137.0, 180.0];
const RATIOS: [f64; 6] = [1.0, 1.5, 2.0 / 3.0, 16.0 / 9.0, 0.8, 2.35];

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// A frame in the middle of the limit, small enough to fit at any angle.
fn middle(angle: f64, ratio: f64) -> CropFrame {
    let height = 60.0;
    CropFrame {
        center: [300.0, 200.0],
        size: [height * ratio, height],
        angle,
    }
}

/// The frame's point that a drag of `handle` leaves where it is, as the
/// canvas's offsets from the document's origin.
fn anchor(frame: &CropFrame, handle: CropHandle) -> [f64; 2] {
    let [x, y] = handle.direction();
    frame.in_document([-x * frame.size[0] / 2.0, -y * frame.size[1] / 2.0])
}

#[test]
fn a_vector_turns_clockwise_on_a_screen_and_back() {
    let right = turned([1.0, 0.0], 90.0);
    // Clockwise on a screen whose y axis points down: right becomes down.
    assert_eq!(right, [0.0, 1.0]);
    let back = turned(turned([3.0, -2.0], 33.0), -33.0);
    assert!(close(back[0], 3.0) && close(back[1], -2.0));
}

#[test]
fn every_handle_keeps_the_ratio_and_the_frame_inside_the_picture_at_any_angle() {
    // Each handle is dragged far past each side of the picture.
    let far = [
        [-5000.0, 200.0],
        [5000.0, 200.0],
        [300.0, -5000.0],
        [300.0, 5000.0],
        [5000.0, 5000.0],
        [-5000.0, -5000.0],
    ];
    for angle in ANGLES {
        for ratio in RATIOS {
            for handle in CropHandle::ALL {
                for to in far {
                    let start = middle(angle, ratio);
                    assert!(start.fits(LIMIT), "the start fits at {angle}");
                    let dragged = start.dragged(handle, to, Some(ratio), LIMIT);
                    let what = format!("{handle:?} to {to:?} at {angle} degrees, ratio {ratio}");
                    assert!(dragged.fits(LIMIT), "inside the picture: {what}");
                    assert!(close(dragged.aspect(), ratio), "the ratio: {what}");
                    assert!(
                        dragged.size[0] >= MIN_CROP - 1e-6 && dragged.size[1] >= MIN_CROP - 1e-6,
                        "not too small: {what}"
                    );
                    assert_eq!(dragged.angle, start.angle);
                    let (was, is) = (anchor(&start, handle), anchor(&dragged, handle));
                    assert!(
                        close(was[0], is[0]) && close(was[1], is[1]),
                        "the opposite side stays: {what}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_handle_pulled_outward_grows_the_frame_until_a_corner_reaches_the_picture_s_edge() {
    for angle in ANGLES {
        for ratio in RATIOS {
            for handle in CropHandle::ALL {
                let start = middle(angle, ratio);
                // Outward, as the canvas shows the handle.
                let [x, y] = handle.direction();
                let to = start.in_document([x * 5000.0, y * 5000.0]);
                let dragged = start.dragged(handle, to, Some(ratio), LIMIT);
                let what = format!("{handle:?} at {angle} degrees, ratio {ratio}");
                assert!(dragged.size[0] > start.size[0], "it grew: {what}");
                // A corner is at the limit: the frame's bounds touch a side.
                let bounds = dragged.bounds();
                let touches = (0..4).any(|side| close(bounds[side], LIMIT[side]));
                assert!(touches, "a corner is at the picture's edge: {what}");
            }
        }
    }
}

#[test]
fn a_frame_of_any_shape_follows_the_pointer_and_stops_at_each_edge_of_the_picture() {
    let start = CropFrame::of_rect([100.0, 100.0, 300.0, 250.0]);
    // Upright: each axis stops at its own edge.
    let grown = start.dragged(CropHandle::BottomRight, [900.0, 300.0], None, LIMIT);
    assert_eq!(grown.rect(), [100.0, 100.0, 590.0, 300.0]);
    let grown = start.dragged(CropHandle::TopLeft, [-50.0, -50.0], None, LIMIT);
    assert_eq!(grown.rect(), [10.0, 20.0, 300.0, 250.0]);
    let grown = start.dragged(CropHandle::Left, [-50.0, 900.0], None, LIMIT);
    assert_eq!(grown.rect(), [10.0, 100.0, 300.0, 250.0]);
    let grown = start.dragged(CropHandle::Right, [900.0, 0.0], None, LIMIT);
    assert_eq!(grown.rect(), [100.0, 100.0, 590.0, 250.0]);
    let grown = start.dragged(CropHandle::Top, [0.0, -900.0], None, LIMIT);
    assert_eq!(grown.rect(), [100.0, 20.0, 300.0, 250.0]);
    let grown = start.dragged(CropHandle::Bottom, [0.0, 900.0], None, LIMIT);
    assert_eq!(grown.rect(), [100.0, 100.0, 300.0, 380.0]);
    // A handle pulled past the opposite side stops at the least size.
    let small = start.dragged(CropHandle::Right, [0.0, 0.0], None, LIMIT);
    assert_eq!(small.rect(), [100.0, 100.0, 100.0 + MIN_CROP, 250.0]);
    // Turned, with no ratio: every handle toward every side stays inside,
    // and a side's handle leaves the other dimension as it is.
    for angle in ANGLES {
        for handle in CropHandle::ALL {
            for to in [
                [-900.0, 200.0],
                [900.0, 200.0],
                [300.0, -900.0],
                [300.0, 900.0],
            ] {
                let start = middle(angle, 1.4);
                let dragged = start.dragged(handle, to, None, LIMIT);
                assert!(dragged.fits(LIMIT), "{handle:?} to {to:?} at {angle}");
                let [x, y] = handle.direction();
                if x == 0.0 {
                    assert!(close(dragged.size[0], start.size[0]));
                }
                if y == 0.0 {
                    assert!(close(dragged.size[1], start.size[1]));
                }
            }
        }
    }
}

#[test]
fn a_frame_moves_until_a_corner_reaches_the_picture_s_edge() {
    for angle in ANGLES {
        let start = middle(angle, 1.5);
        for by in [
            [-9000.0, 0.0],
            [9000.0, 0.0],
            [0.0, -9000.0],
            [0.0, 9000.0],
            [40.0, -25.0],
        ] {
            let moved = start.moved(by, LIMIT);
            assert!(moved.fits(LIMIT), "moved by {by:?} at {angle}");
            assert_eq!((moved.size, moved.angle), (start.size, start.angle));
        }
        let moved = start.moved([40.0, -25.0], LIMIT);
        assert!(close(moved.center[0], 340.0) && close(moved.center[1], 175.0));
        let bounds = start.moved([9000.0, 0.0], LIMIT).bounds();
        assert!(close(bounds[2], LIMIT[2]));
    }
}

#[test]
fn choosing_a_ratio_fits_the_frame_about_its_centre_and_a_swap_gives_it_back() {
    let start = CropFrame::of_rect([200.0, 150.0, 380.0, 270.0]);
    let wide = start.with_ratio(16.0 / 9.0, LIMIT);
    assert!(close(wide.aspect(), 16.0 / 9.0));
    assert_eq!(wide.center, start.center);
    assert!(close(wide.size[0] * wide.size[1], 180.0 * 120.0));
    let tall = wide.with_ratio(9.0 / 16.0, LIMIT);
    let again = tall.with_ratio(16.0 / 9.0, LIMIT);
    assert!(close(again.size[0], wide.size[0]) && close(again.size[1], wide.size[1]));
    // The whole picture fitted to a ratio is the largest frame of that
    // ratio about the middle, at any angle.
    for angle in ANGLES {
        for ratio in RATIOS {
            let whole = CropFrame::largest(LIMIT, angle, None);
            let fitted = whole.with_ratio(ratio, LIMIT);
            assert!(fitted.fits(LIMIT) && close(fitted.aspect(), ratio));
        }
    }
}

#[test]
fn the_largest_frame_inside_a_turned_picture_touches_its_edges_and_no_frame_is_larger() {
    for angle in ANGLES {
        let any = CropFrame::largest(LIMIT, angle, None);
        assert!(any.fits(LIMIT), "any shape fits at {angle}");
        let grown = CropFrame {
            size: [any.size[0] * 1.001, any.size[1] * 1.001],
            ..any
        };
        assert!(!grown.fits(LIMIT), "nothing larger fits at {angle}");
        for ratio in RATIOS {
            let shaped = CropFrame::largest(LIMIT, angle, Some(ratio));
            assert!(shaped.fits(LIMIT), "ratio {ratio} fits at {angle}");
            assert!(close(shaped.aspect(), ratio));
            let grown = CropFrame {
                size: [shaped.size[0] * 1.001, shaped.size[1] * 1.001],
                ..shaped
            };
            assert!(
                !grown.fits(LIMIT),
                "ratio {ratio} is the largest at {angle}"
            );
            assert!(
                shaped.size[0] * shaped.size[1] <= any.size[0] * any.size[1] + 1e-6,
                "no shape has more area than the largest at {angle}"
            );
        }
    }
    // Upright, the largest frame is the picture; turned a quarter turn, the
    // picture with its width and height changed places.
    assert_eq!(CropFrame::largest(LIMIT, 0.0, None).size, [580.0, 360.0]);
    assert_eq!(CropFrame::largest(LIMIT, 90.0, None).size, [360.0, 580.0]);
    // A known case: a square turned 45 degrees holds a square 1/sqrt(2) of
    // its side.
    let square = CropFrame::largest([0.0, 0.0, 100.0, 100.0], 45.0, Some(1.0));
    assert!(close(square.size[0], 100.0 / 2f64.sqrt()));
}

#[test]
fn turning_the_picture_shrinks_the_frame_to_stay_inside_and_turning_back_restores_it() {
    let whole = CropFrame::of_rect(LIMIT);
    let mut last = whole.size[0];
    for angle in [1.0, 5.0, 15.0, 30.0, 45.0] {
        let frame = whole.turned_to(angle, LIMIT);
        assert!(frame.fits(LIMIT));
        assert!(close(frame.aspect(), whole.aspect()), "the shape is kept");
        assert_eq!(frame.center, whole.center);
        assert!(frame.size[0] < last, "more turn, smaller frame");
        last = frame.size[0];
    }
    assert_eq!(
        whole.turned_to(20.0, LIMIT).turned_to(0.0, LIMIT).angle,
        0.0
    );
    // The turn is taken from the frame as it was, so it grows back.
    assert_eq!(whole.turned_to(0.0, LIMIT), whole);
    // A small frame in the middle has room at any angle.
    let small = middle(0.0, 1.5);
    assert_eq!(small.turned_to(33.0, LIMIT).size, small.size);
    // An angle is kept from just above -180 to 180.
    assert_eq!(small.turned_to(270.0, LIMIT).angle, -90.0);
    assert_eq!(small.turned_to(-180.0, LIMIT).angle, 180.0);
    assert_eq!(small.turned_to(89.9999999, LIMIT).angle, 90.0);
}

#[test]
fn a_quarter_turn_changes_the_frame_s_width_and_height_and_keeps_what_it_covers() {
    let start = CropFrame::of_rect([100.0, 50.0, 400.0, 250.0]);
    let turned = start.quarter_turned(true);
    assert_eq!((turned.size, turned.angle), ([200.0, 300.0], 90.0));
    assert_eq!(turned.bounds(), start.bounds());
    assert!(turned.fits(LIMIT));
    let back = turned.quarter_turned(false);
    assert_eq!(back, start);
    let mut frame = start;
    for _ in 0..4 {
        frame = frame.quarter_turned(true);
        assert_eq!(frame.bounds(), start.bounds());
    }
    assert_eq!(frame, start);
    // The picture's top left corner is the frame's top right once the
    // picture is turned a quarter turn clockwise.
    let corners = turned.corners();
    assert_eq!(corners[1], [100.0, 50.0]);
}

#[test]
fn a_press_takes_a_handle_the_inside_or_the_outside() {
    for angle in [0.0, 25.0] {
        let frame = middle(angle, 2.0);
        let at = |offset: [f64; 2]| frame.grip_at(frame.in_document(offset), 4.0);
        assert_eq!(at([0.0, 0.0]), CropGrip::Inside);
        assert_eq!(at([-60.0, -30.0]), CropGrip::Handle(CropHandle::TopLeft));
        assert_eq!(at([62.0, 28.0]), CropGrip::Handle(CropHandle::BottomRight));
        assert_eq!(at([60.0, 0.0]), CropGrip::Handle(CropHandle::Right));
        assert_eq!(at([10.0, -31.0]), CropGrip::Handle(CropHandle::Top));
        assert_eq!(at([0.0, 33.0]), CropGrip::Handle(CropHandle::Bottom));
        assert_eq!(at([-57.0, 5.0]), CropGrip::Handle(CropHandle::Left));
        assert_eq!(at([90.0, 0.0]), CropGrip::Outside);
        assert_eq!(at([0.0, -40.0]), CropGrip::Outside);
    }
}

#[test]
fn a_frame_becomes_a_crop_of_whole_pixels_inside_the_picture() {
    // Upright: the rectangle's edges, rounded.
    let frame = CropFrame::of_rect([100.4, 50.6, 300.2, 250.0]);
    let record = frame.record(LIMIT).unwrap();
    assert_eq!(
        record,
        CropRecord::Region {
            x: 100,
            y: 51,
            width: 200,
            height: 199,
            angle: 0.0
        }
    );
    assert_eq!(
        CropFrame::of_record(record, LIMIT).rect(),
        [100.0, 51.0, 300.0, 250.0]
    );
    // Too small to be meant.
    assert_eq!(
        CropFrame::of_rect([10.0, 20.0, 15.0, 200.0]).record(LIMIT),
        None
    );
    // Turned: the record's frame is inside the picture and within a pixel
    // of the frame it was made from.
    for angle in ANGLES {
        for ratio in RATIOS {
            let frame = CropFrame::largest(LIMIT, angle, Some(ratio));
            let record = frame.record(LIMIT).unwrap();
            let read = CropFrame::of_record(record, LIMIT);
            assert!(read.fits(LIMIT), "{angle} degrees, ratio {ratio}");
            assert_eq!(read.angle, frame.angle);
            assert!((read.size[0] - frame.size[0]).abs() <= 3.0);
            assert!((read.size[1] - frame.size[1]).abs() <= 3.0);
            assert!((read.center[0] - frame.center[0]).abs() <= 1.0);
            // What was read back is written the same again.
            assert_eq!(read.record(LIMIT), Some(record));
        }
    }
    // A quarter turn keeps the picture's pixels: the turned rectangle
    // starts on a whole pixel, so width and height are both even or odd.
    let frame = CropFrame {
        center: [300.0, 200.0],
        size: [101.0, 200.0],
        angle: 90.0,
    };
    let CropRecord::Region { width, height, .. } = frame.record(LIMIT).unwrap() else {
        panic!("a region");
    };
    assert_eq!((width, height), (101, 199));
    // A turned frame's corner before the turn can be outside the picture:
    // a tall picture turned a quarter turn.
    let tall = [0.0, 0.0, 100.0, 300.0];
    let record = CropFrame::largest(tall, 90.0, None).record(tall).unwrap();
    assert_eq!(
        record,
        CropRecord::Region {
            x: -100,
            y: 100,
            width: 300,
            height: 100,
            angle: 90.0
        }
    );
}

#[test]
fn a_crop_that_is_not_a_rectangle_is_the_limit_and_the_limit_is_the_automatic_crop() {
    assert_eq!(crop_limit(None, (600, 400)), [0.0, 0.0, 600.0, 400.0]);
    assert_eq!(crop_limit(Some([10, 20, 580, 360]), (600, 400)), LIMIT);
    for record in [CropRecord::Automatic, CropRecord::Whole] {
        assert_eq!(
            CropFrame::of_record(record, LIMIT),
            CropFrame::of_rect(LIMIT)
        );
    }
    // An upright rectangle keeps the part of it the limit holds.
    let wide = CropRecord::Region {
        x: 0,
        y: 0,
        width: 600,
        height: 100,
        angle: 0.0,
    };
    assert_eq!(
        CropFrame::of_record(wide, LIMIT).rect(),
        [10.0, 20.0, 590.0, 100.0]
    );
}

#[test]
fn a_document_keeps_the_trimmed_crop_which_is_upright() {
    let mut document = Document::new("Mosaic");
    document.crop = CropRecord::Trimmed;
    let written = document.to_json();
    let value: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(value["crop"], serde_json::json!({ "kind": "trimmed" }));
    let read = Document::from_json(&written).unwrap();
    assert_eq!(read.crop, CropRecord::Trimmed);
    assert!(!read.crop.is_automatic());
    assert_eq!(read.crop.angle(), 0.0);
    assert_eq!(read.crop.quarter_turns(), 0);
    // The Crop tool starts from its limit, as it does from a whole
    // picture: a drawn crop stays inside what every input covers.
    assert_eq!(
        CropFrame::of_record(CropRecord::Trimmed, LIMIT).rect(),
        CropFrame::of_record(CropRecord::Whole, LIMIT).rect()
    );
}

#[test]
fn a_document_keeps_a_crop_s_angle_and_one_saved_without_it_reads_as_upright() {
    // A document as main wrote it: a rectangle with no angle.
    let mut document = Document::new("Iris");
    document.crop = CropRecord::Region {
        x: 12,
        y: 34,
        width: 560,
        height: 320,
        angle: 0.0,
    };
    let written = document.to_json();
    assert!(
        !written.contains("angle"),
        "an upright crop writes no angle"
    );
    let mut value: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(
        value["crop"],
        serde_json::json!({ "kind": "region", "x": 12, "y": 34, "width": 560, "height": 320 })
    );
    let read = Document::from_json(&written).unwrap();
    assert_eq!(read.crop.angle(), 0.0);
    assert_eq!(read, document);
    // It is written back as it was read.
    assert_eq!(read.to_json(), written);

    // With an angle, the angle is written and read back.
    document.crop = CropRecord::Region {
        x: -40,
        y: 34,
        width: 560,
        height: 320,
        angle: -7.25,
    };
    let turned = document.to_json();
    let read = Document::from_json(&turned).unwrap();
    assert_eq!(read.crop, document.crop);
    assert_eq!(read.crop.angle(), -7.25);
    assert_eq!(read.to_json(), turned);
    value["crop"]["angle"] = serde_json::json!(-7.25);
    value["crop"]["x"] = serde_json::json!(-40);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&turned).unwrap()["crop"],
        value["crop"]
    );

    // The automatic crop and the whole picture have no angle, and the
    // automatic crop is not written at all.
    document.crop = CropRecord::Automatic;
    assert!(!document.to_json().contains("\"crop\""));
    assert_eq!(CropRecord::Whole.angle(), 0.0);
}

/// A picture whose sample at each pixel tells where the pixel is: one
/// channel is the pixel's column and the next its row.
fn numbered(width: usize, height: usize) -> seiza_stacking::LinearImage {
    let mut data = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
            data.extend([x as f32, y as f32, (x + 1000 * y) as f32]);
        }
    }
    seiza_stacking::LinearImage {
        width,
        height,
        channels: 3,
        data,
    }
}

/// The part of `image` that [`CropFrame::rendered_region`] gives.
fn region_of(image: &seiza_stacking::LinearImage, region: [u32; 4]) -> seiza_stacking::LinearImage {
    let [x, y, width, height] = region.map(|value| value as usize);
    let mut data = Vec::with_capacity(width * height * 3);
    for row in y..y + height {
        let from = (row * image.width + x) * 3;
        data.extend_from_slice(&image.data[from..from + width * 3]);
    }
    seiza_stacking::LinearImage {
        width,
        height,
        channels: 3,
        data,
    }
}

fn turned_picture(
    frame: &CropFrame,
    picture: &seiza_stacking::LinearImage,
) -> seiza_stacking::LinearImage {
    let region = frame.rendered_region((picture.width as u32, picture.height as u32));
    frame
        .turned_out(&region_of(picture, region), [region[0], region[1]])
        .unwrap()
}

/// [`turned_picture`] read bilinearly, as an export was before it used
/// Lanczos-3.
fn turned_picture_bilinear(
    frame: &CropFrame,
    picture: &seiza_stacking::LinearImage,
) -> seiza_stacking::LinearImage {
    let region = frame.rendered_region((picture.width as u32, picture.height as u32));
    frame
        .turned_out_with(
            &region_of(picture, region),
            [region[0], region[1]],
            seiza_stacking::Interpolation::Bilinear,
        )
        .unwrap()
}

/// A grey picture of `width` by `height` with every channel `at(x, y)`.
fn grey(
    width: usize,
    height: usize,
    at: impl Fn(usize, usize) -> f32,
) -> seiza_stacking::LinearImage {
    let mut data = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
            data.extend([at(x, y); 3]);
        }
    }
    seiza_stacking::LinearImage {
        width,
        height,
        channels: 3,
        data,
    }
}

#[test]
fn a_crop_turned_by_quarter_turns_keeps_the_picture_s_pixels() {
    let picture = numbered(60, 40);
    let pixel = |image: &seiza_stacking::LinearImage, x: usize, y: usize| {
        let at = (y * image.width + x) * 3;
        [image.data[at], image.data[at + 1]]
    };
    // Upright: the rectangle itself.
    let upright = CropFrame::of_rect([10.0, 5.0, 40.0, 25.0]);
    let image = turned_picture(&upright, &picture);
    assert_eq!((image.width, image.height), (30, 20));
    assert_eq!(pixel(&image, 0, 0), [10.0, 5.0]);
    assert_eq!(pixel(&image, 29, 19), [39.0, 24.0]);
    // A quarter turn clockwise: the picture's bottom left corner is the
    // top left of what is shown, and its rows run across.
    let quarter = upright.quarter_turned(true);
    let image = turned_picture(&quarter, &picture);
    assert_eq!((image.width, image.height), (20, 30));
    for (x, y) in [(0, 0), (19, 0), (0, 29), (19, 29), (7, 11)] {
        assert_eq!(
            pixel(&image, x, y),
            [10.0 + y as f32, 24.0 - x as f32],
            "at {x}, {y}"
        );
    }
    // Half a turn: the picture upside down.
    let half = quarter.quarter_turned(true);
    let image = turned_picture(&half, &picture);
    assert_eq!((image.width, image.height), (30, 20));
    for (x, y) in [(0, 0), (29, 19), (12, 3)] {
        assert_eq!(
            pixel(&image, x, y),
            [39.0 - x as f32, 24.0 - y as f32],
            "at {x}, {y}"
        );
    }
    // A quarter turn the other way, of the whole picture: its edges are
    // the document's, and every sample is still a pixel.
    let whole = CropFrame::of_rect([0.0, 0.0, 60.0, 40.0]).quarter_turned(false);
    let image = turned_picture(&whole, &picture);
    assert_eq!((image.width, image.height), (40, 60));
    for (x, y) in [(0, 0), (39, 0), (0, 59), (39, 59), (20, 30)] {
        assert_eq!(
            pixel(&image, x, y),
            [59.0 - y as f32, x as f32],
            "at {x}, {y}"
        );
    }
}

#[test]
fn a_crop_turned_by_any_angle_shows_each_pixel_from_where_the_frame_puts_it() {
    // The numbered picture is a ramp across and a ramp down. Each sample
    // is the document point it was read at, less the half pixel between a
    // pixel's corner and its middle. Bilinear resampling keeps a ramp
    // exactly, so it shows that the frame is read from the right place.
    // Lanczos-3, which an export uses, is within a fiftieth of a pixel of
    // a ramp: its weights do not balance exactly about the sample.
    let picture = numbered(200, 150);
    for angle in [7.5, -20.0, 45.0, 133.0] {
        let frame = CropFrame {
            center: [100.0, 75.0],
            size: [60.0, 40.0],
            angle,
        };
        assert!(frame.fits([0.0, 0.0, 200.0, 150.0]));
        for (image, within) in [
            (turned_picture_bilinear(&frame, &picture), 1e-3),
            (turned_picture(&frame, &picture), 0.025),
        ] {
            assert_eq!((image.width, image.height), (60, 40));
            for y in 0..40 {
                for x in 0..60 {
                    let point = frame.in_document([x as f64 + 0.5 - 30.0, y as f64 + 0.5 - 20.0]);
                    let at = (y * 60 + x) * 3;
                    let read = [f64::from(image.data[at]), f64::from(image.data[at + 1])];
                    assert!(
                        (read[0] - (point[0] - 0.5)).abs() < within
                            && (read[1] - (point[1] - 0.5)).abs() < within,
                        "at {x}, {y} turned {angle}: read {read:?}, expected {point:?}"
                    );
                }
            }
        }
    }
    // The largest frame in the turned picture has corners on the
    // document's edge, where a sample has no pixel beyond it to be
    // interpolated from. Every sample is still a value of the picture.
    let limit = [0.0, 0.0, 200.0, 150.0];
    let frame = CropFrame::largest(limit, 30.0, None);
    let record = frame.record(limit).unwrap();
    let image = turned_picture(&CropFrame::of_record(record, limit), &picture);
    assert!(image.data.iter().all(|value| value.is_finite()));
}

#[test]
fn a_turned_export_is_sharper_than_bilinear_and_does_not_ring_beside_a_star() {
    let frame = CropFrame {
        center: [100.0, 75.0],
        size: [80.0, 60.0],
        angle: 7.5,
    };
    assert!(frame.fits([0.0, 0.0, 200.0, 150.0]));
    // Stripes one pixel wide, 0.8 and 0.2: the finest pattern a picture
    // holds. How far the turned picture swings about their mean is how
    // much of them is left.
    let stripes = grey(200, 150, |x, _| if x % 2 == 0 { 0.8 } else { 0.2 });
    let swing = |image: &seiza_stacking::LinearImage| {
        let squares: f64 = image
            .data
            .iter()
            .map(|&value| (f64::from(value) - 0.5).powi(2))
            .sum();
        (squares / image.data.len() as f64).sqrt() / 0.3
    };
    let sharp = swing(&turned_picture(&frame, &stripes));
    let soft = swing(&turned_picture_bilinear(&frame, &stripes));
    // Measured: 0.71 with Lanczos-3 and 0.57 read bilinearly.
    assert!(sharp > 0.66, "an export keeps {sharp} of the stripes");
    assert!(soft < 0.62, "bilinear keeps {soft} of the stripes");

    // A star of one pixel, 1.0 on a sky of 0.1. Lanczos alone would dip
    // below the sky in a ring around it; Seiza limits each sample to the
    // pixels it was interpolated from.
    let star = grey(200, 150, |x, y| if (x, y) == (101, 73) { 1.0 } else { 0.1 });
    let turned = turned_picture(&frame, &star);
    let (lowest, highest) = turned
        .data
        .iter()
        .fold((f32::MAX, f32::MIN), |(low, high), &value| {
            (low.min(value), high.max(value))
        });
    let soft_peak = turned_picture_bilinear(&frame, &star)
        .data
        .iter()
        .fold(f32::MIN, |high, &value| high.max(value));
    assert_eq!(lowest, 0.1, "no sample is below the sky");
    // Measured: the star is 0.88 at its brightest with Lanczos-3, and
    // 0.68 read bilinearly.
    assert!(highest <= 1.0 && highest > 0.82, "the star is {highest}");
    assert!(soft_peak < 0.75, "bilinear leaves the star {soft_peak}");
}
