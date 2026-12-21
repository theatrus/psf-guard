//! A frame's red, green and blue as the luma and chroma planes an encoder
//! takes.
//!
//! Both platforms' encoders take a frame as two planes: one of luma, at
//! every pixel, and one of chroma, a blue and a red difference for each
//! two by two pixels. An 8-bit frame is NV12 (`420v` on macOS). A 10-bit
//! frame is P010 (`x420` on macOS): each value in the upper 10 bits of 16,
//! low byte first. The values are in the video range, where black is 16 of
//! 255 and white 235.
//!
//! A chroma value sits at the left of its two columns and between its two
//! rows, where MPEG-2, H.264 and HEVC put it unless a video says another
//! place. It is a quarter of the column before, half of its own column and
//! a quarter of the column after, over both rows.

use rayon::prelude::*;

/// Where a frame's planes are written.
pub(crate) struct Planes<'a> {
    pub luma: &'a mut [u8],
    /// The bytes from one row of luma to the next.
    pub luma_stride: usize,
    pub chroma: &'a mut [u8],
    /// The bytes from one row of chroma to the next.
    pub chroma_stride: usize,
}

/// How much of red and of blue is in luma. Green is the rest.
#[derive(Clone, Copy)]
pub(crate) struct Matrix {
    red: f32,
    blue: f32,
}

impl Matrix {
    /// BT.709's, for an SDR video.
    pub const BT709: Self = Self {
        red: 0.2126,
        blue: 0.0722,
    };
    /// BT.2020's, not constant luminance, for an HDR10 video.
    pub const BT2020: Self = Self {
        red: 0.2627,
        blue: 0.0593,
    };

    /// Luma, and the blue and red differences from −0.5 to 0.5, of red,
    /// green and blue from 0 to 1.
    fn of(self, [red, green, blue]: [f32; 3]) -> [f32; 3] {
        let luma = self.red * red + (1.0 - self.red - self.blue) * green + self.blue * blue;
        [
            luma,
            (blue - luma) / (2.0 * (1.0 - self.blue)),
            (red - luma) / (2.0 * (1.0 - self.red)),
        ]
    }
}

/// One value of a frame, and how a plane holds a value of its depth.
pub(crate) trait Sample: Copy + Sync {
    /// The bytes of one value in a plane.
    const BYTES: usize;
    /// The value from 0 to 1.
    fn unit(self) -> f32;
    /// Writes luma from 0 to 1.
    fn luma(value: f32, out: &mut [u8]);
    /// Writes a difference from −0.5 to 0.5.
    fn chroma(value: f32, out: &mut [u8]);
}

/// 8 bits in, 8 bits out.
impl Sample for u8 {
    const BYTES: usize = 1;

    fn unit(self) -> f32 {
        f32::from(self) / 255.0
    }

    fn luma(value: f32, out: &mut [u8]) {
        out[0] = (16.0 + 219.0 * value).round().clamp(16.0, 235.0) as u8;
    }

    fn chroma(value: f32, out: &mut [u8]) {
        out[0] = (128.0 + 224.0 * value).round().clamp(16.0, 240.0) as u8;
    }
}

/// 16 bits in, 10 bits out in the upper bits of 16.
impl Sample for u16 {
    const BYTES: usize = 2;

    fn unit(self) -> f32 {
        f32::from(self) / 65_535.0
    }

    fn luma(value: f32, out: &mut [u8]) {
        let ten = (64.0 + 876.0 * value).round().clamp(64.0, 940.0) as u16;
        out.copy_from_slice(&(ten << 6).to_le_bytes());
    }

    fn chroma(value: f32, out: &mut [u8]) {
        let ten = (512.0 + 896.0 * value).round().clamp(64.0, 960.0) as u16;
        out.copy_from_slice(&(ten << 6).to_le_bytes());
    }
}

/// The bytes the luma plane and the chroma plane of a frame need, with
/// rows `luma_stride` and `chroma_stride` apart.
pub(crate) fn plane_bytes(
    height: usize,
    luma_stride: usize,
    chroma_stride: usize,
) -> (usize, usize) {
    (luma_stride * height, chroma_stride * (height / 2))
}

/// Writes `frame` to `planes`. `frame` is red, green and blue for each
/// pixel, row after row, already on the video's curve. `width` and
/// `height` are even, and the planes hold [`plane_bytes`] at least.
pub(crate) fn fill<S: Sample>(
    frame: &[S],
    width: usize,
    height: usize,
    matrix: Matrix,
    planes: Planes<'_>,
) {
    let row = width * 3;
    let (luma_bytes, chroma_bytes) = plane_bytes(height, planes.luma_stride, planes.chroma_stride);
    assert!(width >= 2 && height >= 2 && width.is_multiple_of(2) && height.is_multiple_of(2));
    assert_eq!(frame.len(), row * height);
    assert!(planes.luma_stride >= width * S::BYTES && planes.chroma_stride >= width * S::BYTES);
    assert!(planes.luma.len() >= luma_bytes && planes.chroma.len() >= chroma_bytes);
    let luma_stride = planes.luma_stride;
    let units = |pixel: &[S; 3]| pixel.map(S::unit);
    planes.luma[..luma_bytes]
        .par_chunks_mut(2 * luma_stride)
        .zip(planes.chroma[..chroma_bytes].par_chunks_mut(planes.chroma_stride))
        .zip(frame.par_chunks_exact(2 * row))
        .for_each(|((luma, chroma), rows)| {
            let (upper, lower) = rows.split_at(row);
            for (line, source) in [upper, lower].into_iter().enumerate() {
                let out = &mut luma[line * luma_stride..][..width * S::BYTES];
                let pixels = source.as_chunks::<3>().0;
                for (pixel, out) in pixels.iter().zip(out.chunks_exact_mut(S::BYTES)) {
                    S::luma(matrix.of(units(pixel))[0], out);
                }
            }
            let pairs = chroma[..width * S::BYTES].chunks_exact_mut(2 * S::BYTES);
            for (pair, out) in pairs.enumerate() {
                let column = 2 * pair;
                let taps = [
                    (column.saturating_sub(1), 0.125),
                    (column, 0.25),
                    ((column + 1).min(width - 1), 0.125),
                ];
                let mut mean = [0.0_f32; 3];
                for source in [upper, lower] {
                    let pixels = source.as_chunks::<3>().0;
                    for (column, weight) in taps {
                        let pixel = units(&pixels[column]);
                        for (sum, value) in mean.iter_mut().zip(pixel) {
                            *sum += weight * value;
                        }
                    }
                }
                let [_, blue, red] = matrix.of(mean);
                let (blue_out, red_out) = out.split_at_mut(S::BYTES);
                S::chroma(blue, blue_out);
                S::chroma(red, red_out);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The planes of a frame of `width` by `height` whose every pixel is
    /// `pixel`, with rows `stride` apart.
    fn planes_of<S: Sample>(
        frame: &[S],
        width: usize,
        height: usize,
        matrix: Matrix,
        stride: usize,
    ) -> (Vec<u8>, Vec<u8>) {
        let (luma_bytes, chroma_bytes) = plane_bytes(height, stride, stride);
        let mut luma = vec![0xAA; luma_bytes];
        let mut chroma = vec![0xAA; chroma_bytes];
        fill(
            frame,
            width,
            height,
            matrix,
            Planes {
                luma: &mut luma,
                luma_stride: stride,
                chroma: &mut chroma,
                chroma_stride: stride,
            },
        );
        (luma, chroma)
    }

    fn ten(bytes: &[u8]) -> u16 {
        let value = u16::from_le_bytes([bytes[0], bytes[1]]);
        assert_eq!(value & 0x3F, 0, "the low six bits are empty");
        value >> 6
    }

    #[test]
    fn an_8_bit_frame_is_in_the_video_range_with_the_bt709_matrix() {
        let flat = |pixel: [u8; 3]| {
            let frame: Vec<u8> = pixel.iter().copied().cycle().take(4 * 2 * 3).collect();
            let (luma, chroma) = planes_of(&frame, 4, 2, Matrix::BT709, 4);
            assert!(luma.iter().all(|value| *value == luma[0]));
            assert!(chroma.chunks(2).all(|pair| pair == &chroma[..2]));
            (luma[0], chroma[0], chroma[1])
        };
        assert_eq!(flat([255, 255, 255]), (235, 128, 128));
        assert_eq!(flat([0, 0, 0]), (16, 128, 128));
        // Red: little luma, the red difference at its most.
        assert_eq!(flat([255, 0, 0]), (63, 102, 240));
        // Blue: the blue difference at its most.
        assert_eq!(flat([0, 0, 255]), (32, 240, 118));
    }

    #[test]
    fn a_16_bit_frame_is_10_bits_in_the_upper_bits_with_the_bt2020_matrix() {
        let flat = |pixel: [u16; 3]| {
            let frame: Vec<u16> = pixel.iter().copied().cycle().take(2 * 2 * 3).collect();
            let (luma, chroma) = planes_of(&frame, 2, 2, Matrix::BT2020, 4);
            (ten(&luma[..2]), ten(&chroma[..2]), ten(&chroma[2..4]))
        };
        assert_eq!(flat([65_535; 3]), (940, 512, 512));
        assert_eq!(flat([0; 3]), (64, 512, 512));
        assert_eq!(flat([65_535, 0, 0]), (294, 387, 960));
    }

    #[test]
    fn rows_farther_apart_than_the_frame_is_wide_keep_what_lies_between() {
        let frame = vec![255_u8; 2 * 4 * 3];
        let (luma, chroma) = planes_of(&frame, 2, 4, Matrix::BT709, 5);
        for row in luma.chunks(5) {
            assert_eq!(row, [235, 235, 0xAA, 0xAA, 0xAA]);
        }
        assert_eq!(chroma.len(), 10);
        for row in chroma.chunks(5) {
            assert_eq!(row, [128, 128, 0xAA, 0xAA, 0xAA]);
        }
    }

    #[test]
    fn a_chroma_value_sits_at_the_left_of_its_two_columns() {
        // Black on the left, white from column 3 on: only red and blue
        // differ from gray where a color changes, so use red.
        let width = 8;
        let mut frame = vec![0_u8; width * 2 * 3];
        for row in frame.chunks_mut(width * 3) {
            for pixel in row.chunks_mut(3).skip(3) {
                pixel[0] = 255;
            }
        }
        let (_, chroma) = planes_of(&frame, width, 2, Matrix::BT709, width);
        let red: Vec<u8> = chroma.chunks(2).map(|pair| pair[1]).collect();
        // Column 0 sees no red. Column 2 sees a quarter of column 3.
        // Column 4 and column 6 see red on every side.
        assert_eq!(red[0], 128);
        assert_eq!(red[1], 156);
        assert_eq!(red[2], 240);
        assert_eq!(red[3], 240);
    }
}
