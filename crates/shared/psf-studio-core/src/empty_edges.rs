//! The empty edges of a stack: pixels at exactly 0 around the picture,
//! where no frame reached.
//!
//! A stack PSF Studio registers itself has no sample (`NaN`) where a frame
//! did not reach, and every measurement leaves those pixels out. A stack
//! made by another program often holds 0 there instead: around a mosaic
//! panel, at the corners of a rotated field, or along a dithered edge. Read
//! as they are, those pixels count as dark sky. They pull down every level
//! measured from the stack, and the automatic crop keeps them.
//!
//! [`leave_out`] finds those pixels and gives them no sample, so the rest
//! of PSF Studio treats them as it treats its own empty edges.
//!
//! A pixel is an empty edge when it is 0 or has no sample, lies in a solid
//! area of such pixels (every pixel around it is one too), and that area
//! reaches the border of the stack. Sky that an earlier program clipped to
//! 0 is scattered among pixels above 0, so it is not solid and stays.

use seiza_stacking::LinearImage;

/// The fewest pixels a solid area of zeros at the border has for it to be
/// an empty edge. A few clipped pixels in a corner stay as they are.
const SMALLEST_AREA: usize = 64;

/// What [`leave_out`] found in one stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmptyEdges {
    /// The pixels that held 0 and now have no sample.
    pub zeros: usize,
    /// Every pixel of the stack's empty edges: those, and the pixels that
    /// had no sample already.
    pub empty: usize,
    /// The pixels of the stack.
    pub pixels: usize,
}

impl EmptyEdges {
    /// The share of the stack that is empty edge, from 0 to 1.
    pub fn share(&self) -> f64 {
        if self.pixels == 0 {
            0.0
        } else {
            self.empty as f64 / self.pixels as f64
        }
    }
}

/// Whether a sample is one an empty edge holds: 0, or no sample.
fn is_blank(sample: f32) -> bool {
    sample == 0.0 || !sample.is_finite()
}

/// Which pixels of a one-channel image are empty edge: see the module.
/// `None` when the image has none, and when nothing of the image would be
/// left.
pub fn find(image: &LinearImage) -> Option<Vec<bool>> {
    let (width, height) = (image.width, image.height);
    if image.channels != 1 || width < 3 || height < 3 {
        return None;
    }
    let data = &image.data;
    let blank = |x: usize, y: usize| is_blank(data[y * width + x]);
    // A pixel is solid when it and the pixels around it are blank. Past
    // the border counts as blank, so an edge two pixels wide is solid.
    let mut solid = vec![false; width * height];
    for y in 0..height {
        let rows = y.saturating_sub(1)..=(y + 1).min(height - 1);
        for x in 0..width {
            if !blank(x, y) {
                continue;
            }
            let columns = x.saturating_sub(1)..=(x + 1).min(width - 1);
            solid[y * width + x] = rows
                .clone()
                .all(|row| columns.clone().all(|column| blank(column, row)));
        }
    }
    // The solid areas that reach the border, each at least the smallest
    // area.
    let mut kept = vec![false; width * height];
    let mut seen = vec![false; width * height];
    let mut area: Vec<usize> = Vec::new();
    let mut waiting: Vec<usize> = Vec::new();
    let border = (0..width)
        .flat_map(|x| [x, (height - 1) * width + x])
        .chain((0..height).flat_map(|y| [y * width, y * width + width - 1]));
    for start in border {
        if !solid[start] || seen[start] {
            continue;
        }
        area.clear();
        waiting.push(start);
        seen[start] = true;
        while let Some(at) = waiting.pop() {
            area.push(at);
            let (x, y) = (at % width, at / width);
            let mut visit = |next: usize| {
                if solid[next] && !seen[next] {
                    seen[next] = true;
                    waiting.push(next);
                }
            };
            if x > 0 {
                visit(at - 1);
            }
            if x + 1 < width {
                visit(at + 1);
            }
            if y > 0 {
                visit(at - width);
            }
            if y + 1 < height {
                visit(at + width);
            }
        }
        if area.len() >= SMALLEST_AREA {
            for at in &area {
                kept[*at] = true;
            }
        }
    }
    drop(seen);
    drop(solid);
    // The blank pixels beside a kept one belong to the edge too: the rim
    // of the area, which has a pixel of the picture beside it.
    let mut empty = vec![false; width * height];
    for y in 0..height {
        let rows = y.saturating_sub(1)..=(y + 1).min(height - 1);
        for x in 0..width {
            if !blank(x, y) {
                continue;
            }
            let columns = x.saturating_sub(1)..=(x + 1).min(width - 1);
            empty[y * width + x] = rows
                .clone()
                .any(|row| columns.clone().any(|column| kept[row * width + column]));
        }
    }
    drop(kept);
    // A whole row or column of blank pixels at the border is an edge
    // however thin: some programs leave a border one pixel wide.
    let blank_row = |y: usize| (0..width).all(|x| blank(x, y));
    let blank_column = |x: usize| (0..height).all(|y| blank(x, y));
    for y in (0..height).take_while(|y| blank_row(*y)) {
        empty[y * width..(y + 1) * width].fill(true);
    }
    for y in (0..height).rev().take_while(|y| blank_row(*y)) {
        empty[y * width..(y + 1) * width].fill(true);
    }
    for x in (0..width).take_while(|x| blank_column(*x)) {
        (0..height).for_each(|y| empty[y * width + x] = true);
    }
    for x in (0..width).rev().take_while(|x| blank_column(*x)) {
        (0..height).for_each(|y| empty[y * width + x] = true);
    }
    // The thin end of an edge is not solid: a rotated frame leaves a
    // wedge that narrows to one pixel. A straight run of blank pixels
    // from the border that passes through the edge found so far is all
    // edge.
    let found = empty.clone();
    let mut run: Vec<usize> = Vec::new();
    let mut take = |line: &mut dyn Iterator<Item = usize>| {
        run.clear();
        run.extend(line.take_while(|at| is_blank(data[*at])));
        if run.iter().any(|at| found[*at]) {
            for at in &run {
                empty[*at] = true;
            }
        }
    };
    for y in 0..height {
        take(&mut (0..width).map(|x| y * width + x));
        take(&mut (0..width).rev().map(|x| y * width + x));
    }
    for x in 0..width {
        take(&mut (0..height).map(|y| y * width + x));
        take(&mut (0..height).rev().map(|y| y * width + x));
    }
    let count = empty.iter().filter(|empty| **empty).count();
    (count > 0 && count < width * height).then_some(empty)
}

/// Gives the empty edges of a one-channel stack no sample, so every
/// measurement leaves them out. `None` when the stack has none.
pub fn leave_out(image: &mut LinearImage) -> Option<EmptyEdges> {
    let empty = find(image)?;
    let mut found = EmptyEdges {
        zeros: 0,
        empty: 0,
        pixels: image.data.len(),
    };
    for (sample, empty) in image.data.iter_mut().zip(&empty) {
        if !*empty {
            continue;
        }
        found.empty += 1;
        if sample.is_finite() {
            found.zeros += 1;
            *sample = f32::NAN;
        }
    }
    Some(found)
}

/// Gives every pixel of `image` without a sample the median of those that
/// have one, for a step that needs a sample everywhere, such as matching
/// stars. An image with no sample at all is left as it is.
pub fn fill(image: &mut LinearImage) {
    if image.data.iter().all(|sample| sample.is_finite()) {
        return;
    }
    // A sample in every few is enough for a level to fill with.
    let step = (image.data.len() / 200_000).max(1);
    let mut samples: Vec<f32> = image
        .data
        .iter()
        .step_by(step)
        .copied()
        .filter(|sample| sample.is_finite())
        .collect();
    if samples.is_empty() {
        samples = image
            .data
            .iter()
            .copied()
            .filter(|sample| sample.is_finite())
            .collect();
    }
    if samples.is_empty() {
        return;
    }
    let middle = samples.len() / 2;
    let (_, median, _) = samples.select_nth_unstable_by(middle, f32::total_cmp);
    let median = *median;
    for sample in &mut image.data {
        if !sample.is_finite() {
            *sample = median;
        }
    }
}

/// Gives `image` no sample wherever `stack` has none. Both are one
/// stack's, in its own frame: a tool's result, or the stars taken out of
/// the stack, has the stack's empty edges.
pub fn copy_onto(stack: &LinearImage, image: &mut LinearImage) {
    for (sample, of_stack) in image.data.iter_mut().zip(&stack.data) {
        if of_stack.is_nan() {
            *sample = f32::NAN;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of `width` by `height` whose sky is noise around 100,
    /// never 0.
    fn sky(width: usize, height: usize) -> LinearImage {
        let data = (0..width * height)
            .map(|at| 100.0 + ((at * 7919) % 13) as f32)
            .collect();
        LinearImage::new(width, height, 1, data).unwrap()
    }

    #[test]
    fn a_stack_without_zeros_has_no_empty_edges() {
        let mut image = sky(40, 30);
        assert_eq!(find(&image), None);
        assert_eq!(leave_out(&mut image), None);
        assert!(image.data.iter().all(|sample| sample.is_finite()));
    }

    #[test]
    fn a_corner_of_zeros_is_left_out_and_the_picture_stays() {
        let (width, height) = (60, 40);
        let mut image = sky(width, height);
        // A corner cut off along a diagonal, as a rotated frame leaves.
        let mut cut = 0;
        for y in 0..height {
            for x in 0..width {
                if x + y < 20 {
                    image.data[y * width + x] = 0.0;
                    cut += 1;
                }
            }
        }
        let found = leave_out(&mut image).expect("a corner of zeros");
        assert_eq!(found.zeros, cut);
        assert_eq!(found.empty, cut);
        assert_eq!(found.pixels, width * height);
        for y in 0..height {
            for x in 0..width {
                let sample = image.data[y * width + x];
                assert_eq!(sample.is_nan(), x + y < 20, "at {x}, {y}");
            }
        }
        // Found once: a second pass changes nothing more.
        let again = leave_out(&mut image).expect("the same corner, without a sample");
        assert_eq!(again.zeros, 0);
        assert_eq!(again.empty, cut);
    }

    #[test]
    fn a_border_two_pixels_wide_is_left_out() {
        let (width, height) = (50, 50);
        let mut image = sky(width, height);
        for y in 0..height {
            for x in 0..width {
                if x < 2 || y < 2 || x >= width - 2 || y >= height - 2 {
                    image.data[y * width + x] = 0.0;
                }
            }
        }
        let found = leave_out(&mut image).expect("a border of zeros");
        assert_eq!(found.zeros, width * height - (width - 4) * (height - 4));
        assert!(image.data[2 * width + 2].is_finite());
        assert!(image.data[width + 1].is_nan());
    }

    #[test]
    fn a_border_one_pixel_wide_is_left_out() {
        let (width, height) = (30, 20);
        let mut image = sky(width, height);
        for y in 0..height {
            for x in 0..width {
                if x == 0 || y == 0 || x == width - 1 || y == height - 1 {
                    image.data[y * width + x] = 0.0;
                }
            }
        }
        let found = leave_out(&mut image).expect("a thin border of zeros");
        assert_eq!(found.zeros, 2 * width + 2 * height - 4);
        assert!(image.data[width + 1].is_finite());
    }

    #[test]
    fn a_wedge_is_left_out_to_its_thin_end() {
        // The edge a slightly rotated frame leaves along the top: 12
        // pixels deep at the left, one pixel deep at the right.
        let (width, height) = (240, 60);
        let mut image = sky(width, height);
        let depth = |x: usize| 12 - x / 20;
        let mut cut = 0;
        for x in 0..width {
            for y in 0..depth(x) {
                image.data[y * width + x] = 0.0;
                cut += 1;
            }
        }
        let found = leave_out(&mut image).expect("a wedge of zeros");
        assert_eq!(found.zeros, cut);
        for x in 0..width {
            for y in 0..height {
                assert_eq!(
                    image.data[y * width + x].is_nan(),
                    y < depth(x),
                    "at {x}, {y}"
                );
            }
        }
    }

    #[test]
    fn a_stack_of_nothing_but_zeros_is_left_as_it_is() {
        let mut image = LinearImage::new(20, 20, 1, vec![0.0; 400]).unwrap();
        assert_eq!(leave_out(&mut image), None);
        assert!(image.data.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn zeros_inside_the_picture_and_scattered_clipped_sky_stay() {
        let (width, height) = (80, 60);
        let mut image = sky(width, height);
        // A solid block of zeros that does not reach the border.
        for y in 20..40 {
            for x in 30..50 {
                image.data[y * width + x] = 0.0;
            }
        }
        // Clipped sky: every other pixel at 0, to the border.
        for y in 0..height {
            for x in 0..10 {
                if (x + y) % 2 == 0 {
                    image.data[y * width + x] = 0.0;
                }
            }
        }
        // A few clipped pixels in a corner.
        for y in height - 3..height {
            for x in width - 3..width {
                image.data[y * width + x] = 0.0;
            }
        }
        assert_eq!(find(&image), None);
    }

    #[test]
    fn pixels_without_a_sample_count_as_empty_edge_and_are_not_changed() {
        let (width, height) = (40, 40);
        let mut image = sky(width, height);
        for y in 0..height {
            for x in 0..12 {
                image.data[y * width + x] = if x < 6 { f32::NAN } else { 0.0 };
            }
        }
        let found = leave_out(&mut image).expect("an edge of both");
        assert_eq!(found.empty, 12 * height);
        assert_eq!(found.zeros, 6 * height);
        assert!((found.share() - 0.3).abs() < 1e-9);
    }

    #[test]
    fn fill_gives_empty_pixels_the_median_of_the_rest() {
        let mut image =
            LinearImage::new(3, 2, 1, vec![f32::NAN, 1.0, 2.0, 3.0, f32::NAN, 100.0]).unwrap();
        fill(&mut image);
        assert_eq!(image.data, vec![3.0, 1.0, 2.0, 3.0, 3.0, 100.0]);
        let mut none = LinearImage::new(2, 1, 1, vec![f32::NAN, f32::NAN]).unwrap();
        fill(&mut none);
        assert!(none.data.iter().all(|sample| sample.is_nan()));
    }

    #[test]
    fn copy_onto_gives_a_result_the_stack_s_empty_edges() {
        let stack = LinearImage::new(2, 2, 1, vec![f32::NAN, 1.0, 2.0, 3.0]).unwrap();
        let mut result = LinearImage::new(2, 2, 1, vec![9.0, 8.0, 7.0, 6.0]).unwrap();
        copy_onto(&stack, &mut result);
        assert!(result.data[0].is_nan());
        assert_eq!(&result.data[1..], &[8.0, 7.0, 6.0]);
    }

    /// Reads the stack at `EMPTY_EDGES_STACK` and prints what is found in
    /// it: for trying the rule on real stacks.
    #[test]
    #[ignore = "reads a stack named in the environment"]
    fn report_a_real_stack() {
        let Ok(path) = std::env::var("EMPTY_EDGES_STACK") else {
            return;
        };
        let mut frame = crate::image_io::open_linear_frame(std::path::Path::new(&path)).unwrap();
        let blank = frame
            .image
            .data
            .iter()
            .filter(|sample| is_blank(**sample))
            .count();
        let without = frame
            .image
            .data
            .iter()
            .filter(|sample| !sample.is_finite())
            .count();
        let found = leave_out(&mut frame.image);
        println!(
            "{path}: {} x {}, {blank} blank pixels of which {without} without a sample; {found:?}",
            frame.image.width, frame.image.height
        );
    }
}
