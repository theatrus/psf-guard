//! The pixel loupe: the picture's own pixels around the pointer, enlarged,
//! with the values of the pixel under it, so clipping is found pixel by
//! pixel.
//!
//! The render thread reads the pixels from the scene of the pane the
//! pointer is over, at full resolution, so the values are the picture's
//! and not the screen's, at any zoom. It draws a wider square than the
//! loupe shows, so a step that reads other pixels has them to read. How the
//! loupe is drawn is in `loupe_panel.rs`.

use super::Studio;
use crate::histogram::{clipping, Clipping};
use gpui::{Pixels, Point};
use psf_studio_scene::pixel_color::past_gamut;
use psf_studio_scene::signal_map::StackSquare;
use seiza_compose::space::OutputSpace;

/// The pixels across and down the loupe. Odd, so one is in the middle.
pub(super) const LOUPE_PIXELS: u32 = 11;
/// The pixels across and down the square the render thread draws to read
/// them. A step that reads other pixels, such as a heal or Clarity, reads
/// them from what is drawn, so the square has this much around the loupe:
/// 128 pixels on each side. A heal that copies from further away than that
/// reads as not healed.
pub(super) const DRAWN_PIXELS: u32 = 257;
/// The color of a pixel clipped to white, as the Clipping view marks it.
pub(super) const CLIPPED_WHITE: u32 = 0xff1414;
/// The color of a pixel clipped to black, as the Clipping view marks it.
pub(super) const CLIPPED_BLACK: u32 = 0x0d59ff;

/// What the loupe asks the render thread to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LoupeRequest {
    /// The pane the pointer is over.
    pub pane: usize,
    /// The document pixel under the pointer.
    pub pixel: [u32; 2],
}

/// The pixels read for a [`LoupeRequest`].
#[derive(Clone, Debug, PartialEq)]
pub struct LoupePixels {
    pub request: LoupeRequest,
    /// The top-left corner of the square read, in document pixels.
    pub origin: [u32; 2],
    /// The square's width and height, in pixels.
    pub size: u32,
    /// Each pixel's red, green and blue, row after row, in the working
    /// space, as the pane draws them.
    pub rgb: Vec<f32>,
    /// The samples of each of the picture's stacks over the square, while
    /// the loupe shows their numbers.
    pub stacks: Vec<StackSquare>,
    /// The brightest value the pane's picture shows: 1 for SDR.
    pub peak: f32,
    /// The part of the document the picture keeps, as left, top, right and
    /// bottom in document pixels, or `None` for all of it.
    pub crop: Option<[f32; 4]>,
    /// How far the picture is turned under `crop`, in degrees clockwise:
    /// a rotated crop's angle. `crop` is then the frame before the turn.
    pub turn: f64,
}

/// Whether the picture keeps the document point `at`: whether `crop`, the
/// frame before the picture is turned by `turn` degrees, holds it. A
/// picture with no crop keeps every point.
pub(super) fn kept(crop: Option<[f32; 4]>, turn: f64, at: [f64; 2]) -> bool {
    let Some(crop) = crop else {
        return true;
    };
    crate::studio_model::CropFrame {
        angle: turn,
        ..crate::studio_model::CropFrame::of_rect(crop.map(f64::from))
    }
    .holds(at)
}

/// The square of the document read around `pixel`: its top-left corner and
/// its side. [`LOUPE_PIXELS`] across with `pixel` in the middle, moved to
/// stay inside a `document` of this width and height, and smaller when the
/// document is.
pub(super) fn square(pixel: [u32; 2], document: (u32, u32)) -> ([u32; 2], u32) {
    square_of(LOUPE_PIXELS, pixel, document)
}

/// The square of the document drawn to read the loupe's: [`DRAWN_PIXELS`]
/// across, placed as [`square`] places the loupe's.
pub(super) fn drawn_square(pixel: [u32; 2], document: (u32, u32)) -> ([u32; 2], u32) {
    square_of(DRAWN_PIXELS, pixel, document)
}

/// The part of a drawn square's red, green and blue that is the square
/// `size` across at `origin`, when the square drawn, `drawn_size` across
/// at `drawn_origin`, holds it.
pub(super) fn cut(
    rgb: &[f32],
    drawn_origin: [u32; 2],
    drawn_size: u32,
    origin: [u32; 2],
    size: u32,
) -> Option<Vec<f32>> {
    let left = origin[0].checked_sub(drawn_origin[0])?;
    let top = origin[1].checked_sub(drawn_origin[1])?;
    if left + size > drawn_size || top + size > drawn_size {
        return None;
    }
    let mut part = Vec::with_capacity((size * size * 3) as usize);
    for row in top..top + size {
        let start = ((row * drawn_size + left) * 3) as usize;
        part.extend_from_slice(rgb.get(start..start + (size * 3) as usize)?);
    }
    Some(part)
}

fn square_of(side: u32, pixel: [u32; 2], document: (u32, u32)) -> ([u32; 2], u32) {
    let size = side.min(document.0).min(document.1).max(1);
    let corner =
        |at: u32, length: u32| at.saturating_sub(size / 2).min(length.saturating_sub(size));
    (
        [corner(pixel[0], document.0), corner(pixel[1], document.1)],
        size,
    )
}

impl LoupePixels {
    /// The red, green and blue of the document pixel at `x`, `y`, when the
    /// square read holds it and the picture keeps it.
    pub(super) fn at(&self, x: u32, y: u32) -> Option<[f32; 3]> {
        let (column, row) = (
            x.checked_sub(self.origin[0])?,
            y.checked_sub(self.origin[1])?,
        );
        if column >= self.size || row >= self.size {
            return None;
        }
        if self.turn == 0.0 {
            if let Some([left, top, right, bottom]) = self.crop
                && !(x as f32 >= left.floor()
                    && (x as f32) < right.ceil()
                    && y as f32 >= top.floor()
                    && (y as f32) < bottom.ceil())
            {
                return None;
            }
        } else if !kept(
            self.crop,
            self.turn,
            [f64::from(x) + 0.5, f64::from(y) + 0.5],
        ) {
            // A turned picture keeps the pixels whose middle its frame holds.
            return None;
        }
        let start = ((row * self.size + column) * 3) as usize;
        let pixel = self.rgb.get(start..start + 3)?;
        Some([pixel[0], pixel[1], pixel[2]])
    }

    /// The pixel under the pointer.
    pub(super) fn pointed(&self) -> Option<[f32; 3]> {
        self.at(self.request.pixel[0], self.request.pixel[1])
    }

    /// A stack's sample at the pixel under the pointer, and the mean of its
    /// samples over the part of the square the picture keeps.
    pub(super) fn stack_samples(&self, square: &StackSquare) -> [Option<f32>; 2] {
        let size = self.size as usize;
        let place = |at: usize| {
            [
                self.origin[0] + (at % size) as u32,
                self.origin[1] + (at / size) as u32,
            ]
        };
        [
            square.mean(|at| place(at) == self.request.pixel),
            square.mean(|at| {
                let [x, y] = place(at);
                self.at(x, y).is_some()
            }),
        ]
    }

    /// The mean luminance of the pixels read that the picture keeps, and
    /// how far they spread about it, as a standard deviation.
    pub(super) fn spread(&self) -> Option<(f32, f32)> {
        let lights: Vec<f64> = (0..self.size)
            .flat_map(|row| (0..self.size).map(move |column| (column, row)))
            .filter_map(|(column, row)| self.at(self.origin[0] + column, self.origin[1] + row))
            .map(|pixel| f64::from(crate::canvas::WORKING_SPACE.luma(pixel)))
            .filter(|light| light.is_finite())
            .collect();
        if lights.is_empty() {
            return None;
        }
        let count = lights.len() as f64;
        let mean = lights.iter().sum::<f64>() / count;
        let variance = lights
            .iter()
            .map(|light| (light - mean).powi(2))
            .sum::<f64>()
            / count;
        Some((mean as f32, variance.sqrt() as f32))
    }

    /// How far the pixel `color` is past the gamut of `space`, as the
    /// canvas shows it: no brighter than the pane's peak.
    pub(super) fn past(&self, color: [f32; 3], space: OutputSpace) -> Option<f32> {
        past_gamut(color.map(|value| value.min(self.peak)), space)
    }

    /// How many of the pixels read that the picture keeps have a color
    /// `space` lacks.
    pub(super) fn out_of_gamut(&self, space: OutputSpace) -> usize {
        (0..self.size)
            .flat_map(|row| (0..self.size).map(move |column| (column, row)))
            .filter_map(|(column, row)| self.at(self.origin[0] + column, self.origin[1] + row))
            .filter(|pixel| self.past(*pixel, space).is_some())
            .count()
    }

    /// How many of the pixels read are clipped to white and to black.
    pub(super) fn clipped(&self) -> (usize, usize) {
        let (mut white, mut black) = (0, 0);
        for row in 0..self.size {
            for column in 0..self.size {
                let pixel = self.at(self.origin[0] + column, self.origin[1] + row);
                match pixel.and_then(|pixel| clipping(pixel, self.peak)) {
                    Some(Clipping::White) => white += 1,
                    Some(Clipping::Black) => black += 1,
                    None => {}
                }
            }
        }
        (white, black)
    }
}

/// A pixel's hue in degrees and its saturation from 0 to 1. `None` for one
/// so near gray that its hue says nothing.
pub(super) fn hue_and_saturation(pixel: [f32; 3]) -> Option<(f32, f32)> {
    let (hue, saturation, _) = crate::studio_model::hue_of(pixel);
    (saturation > 0.005).then_some((hue, saturation))
}

/// A working-space pixel as an sRGB color for a swatch, with what is above
/// SDR white drawn as white.
pub(super) fn swatch(pixel: [f32; 3]) -> u32 {
    let shown = crate::canvas::WORKING_SPACE
        .map_to_display(pixel, seiza_compose::space::WorkingSpace::Srgb)
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u32);
    shown[0] << 16 | shown[1] << 8 | shown[2]
}

impl Studio {
    /// Turns the loupe on or off. Off stops the reading.
    pub(super) fn set_loupe(&mut self, on: bool) {
        self.loupe_on = on;
        if !on {
            self.loupe_at = None;
            self.ask_loupe(None);
        }
    }

    /// Asks the render thread for the pixels of `request`, when it is not
    /// what is asked for already.
    pub(super) fn ask_loupe(&mut self, request: Option<LoupeRequest>) {
        if self.canvas.read(|shared| shared.canvas.loupe) != request {
            self.canvas.edit(|canvas| canvas.loupe = request);
        }
    }

    /// Follows the pointer with the loupe: the pixels around `position`
    /// are read when it is over a pane's picture, and none when it is not.
    pub(super) fn point_loupe(&mut self, position: Point<Pixels>) {
        let bounds = self.canvas_bounds.get();
        let request = bounds
            .contains(&position)
            .then(|| self.pane_and_document(position))
            .and_then(|(pane, at)| {
                let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
                let (crop, turn) = self
                    .canvas
                    .read(|shared| (shared.canvas.crop, shared.canvas.turn));
                let in_document = at[0] >= 0.0
                    && at[0] < f64::from(width)
                    && at[1] >= 0.0
                    && at[1] < f64::from(height);
                (in_document && kept(crop, turn, at)).then(|| LoupeRequest {
                    pane,
                    pixel: [at[0].floor() as u32, at[1].floor() as u32],
                })
            });
        self.loupe_at = request.is_some().then_some(position);
        self.ask_loupe(request);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_square_read_keeps_the_pixel_in_the_middle_and_stays_in_the_document() {
        assert_eq!(square([100, 50], (1000, 800)), ([95, 45], 11));
        // At a corner the square stays inside, and the pixel is off its
        // middle.
        assert_eq!(square([2, 799], (1000, 800)), ([0, 789], 11));
        assert_eq!(square([999, 0], (1000, 800)), ([989, 0], 11));
        // A document smaller than the loupe is read in a square of its
        // shorter side.
        assert_eq!(square([3, 3], (8, 5)), ([1, 0], 5));
    }

    fn pixels(crop: Option<[f32; 4]>) -> LoupePixels {
        // Three by three from (10, 20): black, mid gray and white in the
        // first row, then gray.
        let mut rgb = vec![0.5_f32; 27];
        rgb[..3].fill(0.0);
        rgb[6..9].copy_from_slice(&[1.0, 0.4, 0.2]);
        LoupePixels {
            request: LoupeRequest {
                pane: 0,
                pixel: [12, 20],
            },
            origin: [10, 20],
            size: 3,
            rgb,
            stacks: Vec::new(),
            peak: 1.0,
            crop,
            turn: 0.0,
        }
    }

    #[test]
    fn the_loupe_s_pixels_are_cut_from_the_square_drawn_around_them() {
        // A 5 by 5 square drawn at (10, 20), each pixel's red its place.
        let drawn: Vec<f32> = (0..25).flat_map(|at| [at as f32, 0.0, 0.0]).collect();
        let part = cut(&drawn, [10, 20], 5, [11, 22], 3).expect("inside");
        let reds: Vec<f32> = part.chunks(3).map(|pixel| pixel[0]).collect();
        assert_eq!(reds, [11.0, 12.0, 13.0, 16.0, 17.0, 18.0, 21.0, 22.0, 23.0]);
        // A square the drawn one does not hold has no pixels.
        assert_eq!(cut(&drawn, [10, 20], 5, [13, 22], 3), None);
        assert_eq!(cut(&drawn, [10, 20], 5, [9, 22], 3), None);
        // The drawn square is placed as the loupe's is, with room around.
        assert_eq!(drawn_square([500, 400], (1000, 800)), ([372, 272], 257));
        assert_eq!(drawn_square([3, 3], (1000, 800)), ([0, 0], 257));
    }

    #[test]
    fn a_pixel_is_read_by_its_place_in_the_document() {
        let read = pixels(None);
        assert_eq!(read.at(10, 20), Some([0.0, 0.0, 0.0]));
        assert_eq!(read.pointed(), Some([1.0, 0.4, 0.2]));
        assert_eq!(read.at(11, 22), Some([0.5, 0.5, 0.5]));
        assert_eq!(read.at(13, 20), None);
        assert_eq!(read.at(9, 20), None);
        // One channel at the peak clips a pixel to white; every channel at
        // 0 clips it to black.
        assert_eq!(read.clipped(), (1, 1));
    }

    #[test]
    fn a_pixel_the_crop_leaves_out_has_no_value() {
        let read = pixels(Some([11.0, 20.0, 40.0, 40.0]));
        assert_eq!(read.at(10, 20), None);
        assert_eq!(read.pointed(), Some([1.0, 0.4, 0.2]));
        assert_eq!(read.clipped(), (1, 0));
    }

    #[test]
    fn a_turned_crop_keeps_the_pixels_its_turned_frame_holds() {
        // A frame 1 wide and 20 high about (11.5, 21.5). Upright it holds
        // the pixels of column 11.
        let mut read = pixels(Some([11.0, 11.5, 12.0, 31.5]));
        assert_eq!(read.at(11, 21), Some([0.5, 0.5, 0.5]));
        assert_eq!(read.at(11, 22), Some([0.5, 0.5, 0.5]));
        assert_eq!(read.at(12, 21), None);
        // With the picture turned a quarter turn the frame lies along row
        // 21 instead: 20 wide and 1 high in the document.
        read.turn = 90.0;
        assert_eq!(read.at(10, 21), Some([0.5, 0.5, 0.5]));
        assert_eq!(read.at(12, 21), Some([0.5, 0.5, 0.5]));
        assert_eq!(read.at(11, 20), None);
        assert_eq!(read.at(11, 22), None);
        assert!(kept(read.crop, 90.0, [2.0, 21.5]));
        assert!(!kept(read.crop, 0.0, [2.0, 21.5]));
        assert!(kept(None, 33.0, [-5.0, 1e6]));
    }

    #[test]
    fn an_hdr_pixel_is_clipped_at_its_pane_s_peak() {
        let mut read = pixels(None);
        read.peak = 4.0;
        assert_eq!(read.clipped(), (0, 1));
        read.rgb[6] = 4.0;
        assert_eq!(read.clipped(), (1, 1));
    }

    #[test]
    fn the_numbers_are_of_the_pixel_and_of_the_square() {
        use psf_studio_core::signal_noise::SkyNoise;
        let mut read = pixels(None);
        let square = StackSquare {
            stack: psf_studio_scene::signal_map::StackNoise {
                input: "ha".to_string(),
                plane: 0,
                measured: SkyNoise {
                    sky: 1.0,
                    noise: 0.5,
                },
                shares: [0.0; 2],
            },
            samples: vec![1.0, 2.0, 6.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        };
        // The pointer is at the third pixel of the first row.
        assert_eq!(read.stack_samples(&square), [Some(6.0), Some(2.0)]);
        // The mean is of what a crop keeps: here the last column.
        read.crop = Some([12.0, 20.0, 40.0, 40.0]);
        assert_eq!(read.stack_samples(&square), [Some(6.0), Some(3.0)]);
        let (mean, spread) = read.spread().expect("pixels");
        assert!((mean - 0.5).abs() < 0.1 && spread < 0.1, "{mean} {spread}");
    }

    #[test]
    fn a_pixel_out_of_gamut_is_counted_as_the_gamut_view_marks_it() {
        let mut read = pixels(None);
        assert_eq!(read.out_of_gamut(OutputSpace::DisplayP3), 0);
        // The pixel under the pointer, pure Rec. 2020 red.
        read.rgb[6..9].copy_from_slice(&[0.8, 0.0, 0.0]);
        assert_eq!(read.out_of_gamut(OutputSpace::DisplayP3), 1);
        assert_eq!(read.out_of_gamut(OutputSpace::Rec2020), 0);
        // Not of a pixel the crop leaves out.
        read.crop = Some([10.0, 20.0, 12.0, 40.0]);
        assert_eq!(read.out_of_gamut(OutputSpace::DisplayP3), 0);
        // The loupe's limits are the view's.
        let view = include_str!("../../../render/src/present.wgsl");
        assert!(view.contains("const OUT_OF_GAMUT: f32 = 1.0 / 512.0;"));
        assert!(view.contains("const GAMUT_FLOOR: f32 = 1.0 / 2048.0;"));
        assert_eq!(psf_studio_scene::pixel_color::OUT_OF_GAMUT, 1.0 / 512.0);
        assert_eq!(psf_studio_scene::pixel_color::GAMUT_FLOOR, 1.0 / 2048.0);
    }

    #[test]
    fn a_pixel_s_hue_is_its_place_on_the_color_wheel() {
        assert_eq!(hue_and_saturation([0.5, 0.5, 0.5]), None);
        assert_eq!(hue_and_saturation([0.0, 0.0, 0.0]), None);
        assert_eq!(hue_and_saturation([1.0, 0.0, 0.0]), Some((0.0, 1.0)));
        assert_eq!(hue_and_saturation([0.0, 0.8, 0.0]), Some((120.0, 1.0)));
        let (hue, saturation) = hue_and_saturation([0.8, 0.4, 0.8]).expect("a color");
        assert!((hue - 300.0).abs() < 0.01 && (saturation - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_swatch_is_the_pixel_s_color_on_an_srgb_display() {
        assert_eq!(swatch([0.0, 0.0, 0.0]), 0x000000);
        assert_eq!(swatch([1.0, 1.0, 1.0]), 0xffffff);
        // Above SDR white is drawn as white.
        assert_eq!(swatch([4.0, 4.0, 4.0]), 0xffffff);
    }
}
