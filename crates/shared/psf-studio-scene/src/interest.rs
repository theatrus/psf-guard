//! The parts of a picture worth a closer view: where its detail is, and
//! where a step changes it most.
//!
//! A video's key frame or stop that magnifies the picture shows one part
//! of it. These measures say which parts hold the most of something, so a
//! person, or an assistant that plans a video, can aim there.

/// A part of a picture, of the size a frame shows at some zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// The pixel of the document at the part's middle.
    pub at: [f32; 2],
    /// The part's width and height, in the document's pixels.
    pub size: [f32; 2],
    /// How much of what was measured the part holds, against the same
    /// area of a picture that has it spread evenly: 1 is the picture's
    /// average, and 3 is three times that.
    pub score: f32,
}

/// A part of a picture as shares of its width and height: its middle, its
/// size and its [`Part::score`].
pub(crate) type PartShares = ([f64; 2], [f64; 2], f32);

/// The longest side a picture is measured at for its detail. A picture
/// made this small has its stars averaged into the sky around them, so
/// what is left is the nebula's structure.
pub(crate) const DETAIL_SIDE: usize = 384;

/// The size of the part of a picture `width` across and `height` down
/// that a frame of the picture's shape shows at `zoom`.
pub(crate) fn part_size(width: usize, height: usize, zoom: f32) -> (usize, usize) {
    let zoom = zoom.max(1.0);
    (
        ((width as f32 / zoom).round() as usize).clamp(1, width.max(1)),
        ((height as f32 / zoom).round() as usize).clamp(1, height.max(1)),
    )
}

/// A value for each pixel of a picture, summed so that the sum over any
/// part is four reads.
///
/// Each pixel counts for at most four times the mean value. A part with
/// much of the value spread over it then holds more than a part with one
/// pixel far above the rest, which a star is.
pub(crate) struct Spread {
    /// The sum of the values above and left of each pixel.
    sums: Vec<f64>,
    width: usize,
    height: usize,
    /// The mean value, before any is held to four times it.
    pub mean: f32,
}

impl Spread {
    /// `values` of a picture `width` across and `height` down.
    pub fn of(values: &[f32], width: usize, height: usize) -> Self {
        let mean = (values.iter().map(|value| f64::from(*value)).sum::<f64>()
            / values.len().max(1) as f64) as f32;
        let most = mean * 4.0;
        let across = width + 1;
        let mut sums = vec![0.0_f64; across * (height + 1)];
        for y in 0..height {
            let mut row = 0.0;
            for x in 0..width {
                row += f64::from(values[y * width + x].min(most));
                sums[(y + 1) * across + x + 1] = sums[y * across + x + 1] + row;
            }
        }
        Self {
            sums,
            width,
            height,
            mean,
        }
    }

    /// The sum over the part of size `part` whose first pixel is `x`,
    /// `y`.
    pub fn over(&self, (x, y): (usize, usize), part: (usize, usize)) -> f64 {
        let across = self.width + 1;
        self.sums[(y + part.1) * across + x + part.0] + self.sums[y * across + x]
            - self.sums[y * across + x + part.0]
            - self.sums[(y + part.1) * across + x]
    }

    /// The first pixel of the part of size `part` in the picture's
    /// middle.
    pub fn middle(&self, part: (usize, usize)) -> (usize, usize) {
        ((self.width - part.0) / 2, (self.height - part.1) / 2)
    }

    /// The `count` parts of size `part` that hold the most, the one that
    /// holds most first, as each part's first pixel and its sum. No part
    /// overlaps one before it, and a part that holds nothing is left
    /// out. Parts are tried an eighth of the part's shorter side apart.
    pub fn most(&self, part: (usize, usize), count: usize) -> Vec<((usize, usize), f64)> {
        if self.width < part.0 || self.height < part.1 || part.0 == 0 || part.1 == 0 {
            return Vec::new();
        }
        let step = (part.0.min(part.1) / 8).max(1);
        let places = |room: usize| (0..=room).step_by(step).chain([room]);
        let mut tried = Vec::new();
        for y in places(self.height - part.1) {
            for x in places(self.width - part.0) {
                tried.push(((x, y), self.over((x, y), part)));
            }
        }
        // The first of two that hold the same stays first.
        tried.sort_by(|one, other| other.1.total_cmp(&one.1));
        let mut chosen: Vec<((usize, usize), f64)> = Vec::new();
        for (at, sum) in tried {
            if chosen.len() >= count || sum <= 0.0 {
                break;
            }
            let apart = |kept: &((usize, usize), f64)| {
                kept.0 .0.abs_diff(at.0) >= part.0 || kept.0 .1.abs_diff(at.1) >= part.1
            };
            if chosen.iter().all(apart) {
                chosen.push((at, sum));
            }
        }
        chosen
    }

    /// A part as shares of the picture, with its score.
    pub fn shares(&self, at: (usize, usize), part: (usize, usize), sum: f64) -> PartShares {
        let (width, height) = (self.width as f64, self.height as f64);
        // What the part would hold of an even spread of the capped sum.
        let even = self.over((0, 0), (self.width, self.height)) * (part.0 * part.1) as f64
            / (width * height);
        (
            [
                (at.0 as f64 + part.0 as f64 / 2.0) / width,
                (at.1 as f64 + part.1 as f64 / 2.0) / height,
            ],
            [part.0 as f64 / width, part.1 as f64 / height],
            if even > 0.0 { (sum / even) as f32 } else { 0.0 },
        )
    }
}

/// How much detail each pixel of a picture has: how far its light is
/// from the pixel's to its right and the one below it. `lights` is the
/// light of each pixel of a picture `width` across and `height` down.
pub(crate) fn detail(lights: &[f32], width: usize, height: usize) -> Vec<f32> {
    let mut detail = vec![0.0; width * height];
    for y in 0..height {
        for x in 0..width {
            let here = lights[y * width + x];
            let right = lights[y * width + (x + 1).min(width - 1)];
            let below = lights[(y + 1).min(height - 1) * width + x];
            detail[y * width + x] = (right - here).abs() + (below - here).abs();
        }
    }
    detail
}

/// The `count` parts of a picture with the most detail, of the size a
/// frame shows at `zoom`, the one with most first. `lights` is the light
/// of each pixel of the picture `width` across and `height` down, made
/// small enough that its stars do not count as detail: see
/// [`DETAIL_SIDE`].
pub(crate) fn detailed_parts(
    lights: &[f32],
    width: usize,
    height: usize,
    zoom: f32,
    count: usize,
) -> Vec<PartShares> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let spread = Spread::of(&detail(lights, width, height), width, height);
    let part = part_size(width, height, zoom);
    spread
        .most(part, count)
        .into_iter()
        .map(|(at, sum)| spread.shares(at, part, sum))
        .collect()
}

/// The light of each pixel of `image` made smaller by a whole number of
/// times until its longer side is at most [`DETAIL_SIDE`], with the
/// smaller picture's width and height. Each pixel is the mean of the
/// pixels it covers, and its light the mean of red, green and blue held
/// to white.
pub(crate) fn small_lights(image: &image::Rgb32FImage) -> (usize, usize, Vec<f32>) {
    let (wide, high) = (image.width() as usize, image.height() as usize);
    let times = wide.max(high).div_ceil(DETAIL_SIDE).max(1);
    let (width, height) = (wide / times, high / times);
    let values = image.as_raw();
    let mut lights = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let mut sum = 0.0;
            for row in y * times..(y + 1) * times {
                let from = (row * wide + x * times) * 3;
                for value in &values[from..from + times * 3] {
                    sum += value.clamp(0.0, 1.0);
                }
            }
            lights.push(sum / (times * times * 3) as f32);
        }
    }
    (width, height, lights)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_that_hold_most_are_found_and_do_not_overlap() {
        let (width, height) = (64, 48);
        let mut values = vec![0.0_f32; width * height];
        // Two patches, the second with half as much, and one pixel far
        // above both.
        for y in 4..12 {
            for x in 8..24 {
                values[y * width + x] = 0.004;
            }
        }
        for y in 30..38 {
            for x in 40..56 {
                values[y * width + x] = 0.002;
            }
        }
        values[40 * width + 5] = 1.0;
        let spread = Spread::of(&values, width, height);
        let part = part_size(width, height, 4.0);
        assert_eq!(part, (16, 12));
        let most = spread.most(part, 3);
        assert_eq!(most.len(), 3);
        // The fuller patch, then the other, then the one pixel.
        let inside = |at: (usize, usize), x: usize, y: usize| {
            (at.0..at.0 + part.0).contains(&x) && (at.1..at.1 + part.1).contains(&y)
        };
        assert!(inside(most[0].0, 16, 8), "{:?}", most[0]);
        assert!(inside(most[1].0, 48, 34), "{:?}", most[1]);
        assert!(inside(most[2].0, 5, 40), "{:?}", most[2]);
        assert!(most[0].1 > most[1].1 && most[1].1 > most[2].1);
        for (one, other) in [(0, 1), (0, 2), (1, 2)] {
            let (one, other) = (most[one].0, most[other].0);
            assert!(one.0.abs_diff(other.0) >= part.0 || one.1.abs_diff(other.1) >= part.1);
        }
        // A part's score is what it holds against an even spread, and
        // its place and size are shares of the picture.
        let (at, size, score) = spread.shares(most[0].0, part, most[0].1);
        assert!(score > 4.0, "{score}");
        assert_eq!(size, [0.25, 0.25]);
        assert!(
            (0.125..=0.375).contains(&at[0]) && (0.125..=0.25).contains(&at[1]),
            "{at:?}"
        );
        // No more parts are given than hold something, and none of a
        // picture with nothing in it.
        assert_eq!(spread.most(part, 9).len(), 3);
        let empty = Spread::of(&vec![0.0; width * height], width, height);
        assert!(empty.most(part, 3).is_empty());
        // A part larger than the picture is not looked for.
        assert!(spread.most((width + 1, 4), 1).is_empty());
    }

    #[test]
    fn detail_is_where_a_picture_s_light_changes_from_pixel_to_pixel() {
        let (width, height) = (48, 32);
        // A flat picture with stripes in its lower right quarter.
        let mut lights = vec![0.2_f32; width * height];
        for y in 16..32 {
            for x in 24..48 {
                if x % 2 == 0 {
                    lights[y * width + x] = 0.4;
                }
            }
        }
        let values = detail(&lights, width, height);
        assert_eq!(values[0], 0.0);
        assert!((values[20 * width + 30] - 0.2).abs() < 1e-6);
        let parts = detailed_parts(&lights, width, height, 2.0, 4);
        // The stripes are the first part. The flat rest has only the
        // stripes' edge, which is far less.
        assert!(
            parts[1..].iter().all(|part| part.2 < parts[0].2 / 4.0),
            "{parts:?}"
        );
        let (at, size, score) = parts[0];
        assert_eq!(size, [0.5, 0.5]);
        assert!(at[0] >= 0.7 && at[1] >= 0.7, "{at:?}");
        assert!(score > 3.0, "{score}");
        // At a zoom of 1 the one part is the whole picture.
        let whole = detailed_parts(&lights, width, height, 1.0, 4);
        assert_eq!(whole, vec![([0.5, 0.5], [1.0, 1.0], 1.0)]);
    }

    #[test]
    fn a_picture_is_measured_small_with_each_pixel_the_mean_of_what_it_covers() {
        // 800 × 400 is made 3 times smaller, to 266 × 133.
        let image = image::Rgb32FImage::from_fn(800, 400, |x, _| {
            image::Rgb(if x < 3 { [0.3, 0.6, 2.0] } else { [0.1; 3] })
        });
        let (width, height, lights) = small_lights(&image);
        assert_eq!((width, height), (266, 133));
        assert_eq!(lights.len(), width * height);
        // Red, green and blue held to white, then their mean.
        assert!((lights[0] - (0.3 + 0.6 + 1.0) / 3.0).abs() < 1e-6);
        assert!((lights[1] - 0.1).abs() < 1e-6);
        // A picture already small is measured as it is.
        let small = image::Rgb32FImage::from_pixel(100, 60, image::Rgb([0.5; 3]));
        assert_eq!(small_lights(&small).0, 100);
    }
}
