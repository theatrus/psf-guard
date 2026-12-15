//! A layer's color in another color space, and which space new layers and
//! the color picker work in.
//!
//! A layer's color is in the working space: Rec. 2020's primaries on the
//! sRGB curve, where Studio adds the layers up. New red, green and blue
//! layers get Rec. 2020's primaries ([`ColorRange::Working`]) unless a person
//! chooses the picture's Color space ([`ColorRange::Output`]). The picker
//! offers only colors inside the picture's Color space unless a person
//! chooses the whole of Rec. 2020.

use seiza_compose::space::{OutputSpace, WorkingSpace};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};

/// The colors Studio offers: those of the picture's Color space, or the
/// whole working space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorRange {
    /// The picture's Color space, set under Export: Display P3 unless a
    /// person picks another.
    Output,
    /// Rec. 2020, the working space.
    Working,
}

impl ColorRange {
    pub const ALL: [Self; 2] = [Self::Output, Self::Working];
    /// New red, green and blue layers get Rec. 2020's primaries, the space
    /// the layers are added up in, unless a person chooses otherwise.
    pub const NEW_LAYERS: Self = Self::Working;
    /// The picker offers the colors inside the picture's Color space unless
    /// a person chooses otherwise.
    pub const PICKER: Self = Self::Output;

    /// [`Self::NEW_LAYERS`], for a setting that was never saved.
    pub fn new_layers() -> Self {
        Self::NEW_LAYERS
    }

    /// [`Self::PICKER`], for a setting that was never saved.
    pub fn picker() -> Self {
        Self::PICKER
    }

    /// The space this range covers for a picture whose Color space is
    /// `output`.
    pub fn space(self, output: OutputSpace) -> OutputSpace {
        match self {
            Self::Output => output,
            Self::Working => OutputSpace::Rec2020,
        }
    }

    /// The range's word in settings files and on the control socket.
    pub fn as_word(self) -> &'static str {
        match self {
            Self::Output => "output",
            Self::Working => "working",
        }
    }

    /// The range by its word.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|range| range.as_word() == word)
    }

    /// The range as a choice in Settings.
    pub fn label(self) -> &'static str {
        match self {
            Self::Output => "Color space",
            Self::Working => "Rec. 2020",
        }
    }
}

/// The range new red, green and blue layers take their primaries from.
static NEW_LAYERS: AtomicU8 = AtomicU8::new(1);

/// The range new red, green and blue layers take their primaries from in
/// this program: [`ColorRange::NEW_LAYERS`] unless [`set_new_layer_colors`]
/// chose another.
pub fn new_layer_colors() -> ColorRange {
    match NEW_LAYERS.load(Ordering::Relaxed) {
        0 => ColorRange::Output,
        _ => ColorRange::Working,
    }
}

/// Sets the range new red, green and blue layers take their primaries from
/// in this program, as a person set it in Settings.
pub fn set_new_layer_colors(range: ColorRange) {
    let value = match range {
        ColorRange::Output => 0,
        ColorRange::Working => 1,
    };
    NEW_LAYERS.store(value, Ordering::Relaxed);
}

/// The matrix that applies `b`, then `a`.
pub(super) fn matrix_product(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut product = [[0.0_f32; 3]; 3];
    for (row, out) in product.iter_mut().enumerate() {
        for (column, value) in out.iter_mut().enumerate() {
            *value = (0..3).map(|at| a[row][at] * b[at][column]).sum();
        }
    }
    product
}

pub(super) fn apply_matrix(matrix: [[f32; 3]; 3], light: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * light[0] + row[1] * light[1] + row[2] * light[2])
}

/// A layer's color as linear light in `space`. A color outside `space` has
/// a channel below 0.
pub(super) fn light_in(color: [f32; 3], space: OutputSpace) -> [f32; 3] {
    let matrix = matrix_product(space.from_xyz(), WorkingSpace::Rec2020.to_xyz());
    let light = color.map(|value| OutputSpace::Srgb.decode(value.max(0.0)));
    apply_matrix(matrix, light)
}

/// A layer's color from linear light in `space`.
pub(super) fn from_light_in(light: [f32; 3], space: OutputSpace) -> [f32; 3] {
    let matrix = matrix_product(WorkingSpace::Rec2020.from_xyz(), space.to_xyz());
    apply_matrix(matrix, light).map(|value| OutputSpace::Srgb.encode(value.max(0.0)))
}

/// A color given in `space`, on the sRGB curve as layer colors are, as a
/// layer's color in the working space.
pub fn color_from_space(color: [f32; 3], space: OutputSpace) -> [f32; 3] {
    from_light_in(
        color.map(|value| OutputSpace::Srgb.decode(value.max(0.0))),
        space,
    )
}

/// A layer's color as `space` holds it, on the sRGB curve: first brought
/// inside `space` ([`super::within_gamut`]) when it is outside.
pub fn color_in_space(color: [f32; 3], space: OutputSpace) -> [f32; 3] {
    let inside = super::within_gamut(color, space);
    light_in(inside, space).map(|value| OutputSpace::Srgb.encode(value.max(0.0)))
}

/// `hue`, in degrees, at the nearest tenth of a degree: the finest a hue
/// control sets. A layer's color is kept above 8 bits, so a whole degree is
/// coarser than the color it sets.
pub fn hue_to_a_tenth(hue: f32) -> f32 {
    (f64::from(hue) * 10.0).round() as f32 / 10.0
}

/// A hue as a label shows it, to a tenth of a degree: "27.4", "240.0". A
/// hue that rounds up to 360 is shown as 0, the same place on the color
/// wheel.
pub fn hue_shown(hue: f32) -> String {
    format!("{:.1}", hue_to_a_tenth(hue).rem_euclid(360.0))
}

/// A hue as a mask's pixel math writes it: to a tenth of a degree, and
/// whole when it is whole, so 240 is "240" and 27.4 is "27.4". A mask
/// saved with a whole hue keeps the math it had.
pub fn hue_in_math(hue: f32) -> String {
    let shown = hue_shown(hue);
    shown.strip_suffix(".0").unwrap_or(&shown).to_string()
}

/// A layer's color as hue in degrees, saturation and brightest component,
/// read in `space` ([`color_in_space`]).
pub fn tone_in(color: [f32; 3], space: OutputSpace) -> (f32, f32, f32) {
    super::hue_of(color_in_space(color, space))
}

/// The layer's color of this hue, saturation and brightest component in
/// `space`.
pub fn color_from_tone_in(hue: f32, saturation: f32, value: f32, space: OutputSpace) -> [f32; 3] {
    color_from_space(super::color_from_hue(hue, saturation, value), space)
}

/// `space`'s red, green and blue as layer colors, each scaled so the three
/// add up to white. Red, green and blue layers in these colors stay inside
/// `space`, and a gray pixel of the three stays gray. Rec. 2020's are its
/// pure primaries.
pub fn primaries_in(space: OutputSpace) -> [[f32; 3]; 3] {
    if space == OutputSpace::Rec2020 {
        // The working space's own primaries, exactly.
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let colors: [[f32; 3]; 3] = std::array::from_fn(|at| {
        let mut primary = [0.0; 3];
        primary[at] = 1.0;
        color_from_space(primary, space)
    });
    // The gains that make the three add up to white: the solution of
    // colors · gains = 1, by Cramer's rule over the colors as columns.
    let determinant = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
        a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
            + c[0] * (a[1] * b[2] - a[2] * b[1])
    };
    let [red, green, blue] = colors;
    let whole = determinant(red, green, blue);
    if whole.abs() < 1e-6 {
        return colors;
    }
    let white = [1.0; 3];
    let gains = [
        determinant(white, green, blue) / whole,
        determinant(red, white, blue) / whole,
        determinant(red, green, white) / whole,
    ];
    std::array::from_fn(|at| colors[at].map(|value| value * gains[at]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primaries_add_up_to_white_inside_their_space() {
        for space in [
            OutputSpace::Srgb,
            OutputSpace::DisplayP3,
            OutputSpace::AdobeRgb,
            OutputSpace::Rec2020,
        ] {
            let primaries = primaries_in(space);
            for channel in 0..3 {
                let sum: f32 = primaries.iter().map(|color| color[channel]).sum();
                assert!((sum - 1.0).abs() < 1e-4, "{space:?}: {primaries:?}");
            }
            for color in primaries {
                assert!(
                    !super::super::outside_gamut(color, space),
                    "{space:?}: {color:?}"
                );
            }
        }
        // Rec. 2020's are its own.
        let own = primaries_in(OutputSpace::Rec2020);
        for (at, color) in own.into_iter().enumerate() {
            for (channel, value) in color.into_iter().enumerate() {
                let expected = if channel == at { 1.0 } else { 0.0 };
                assert!((value - expected).abs() < 1e-4, "{own:?}");
            }
        }
    }

    #[test]
    fn a_tone_in_a_space_reads_back() {
        let color = color_from_tone_in(200.0, 0.7, 0.9, OutputSpace::DisplayP3);
        let (hue, saturation, value) = tone_in(color, OutputSpace::DisplayP3);
        assert!((hue - 200.0).abs() < 0.1, "{hue}");
        assert!((saturation - 0.7).abs() < 1e-3, "{saturation}");
        assert!((value - 0.9).abs() < 1e-3, "{value}");
        // The working space's tone is the color's own.
        assert_eq!(
            tone_in([0.2, 0.5, 0.9], OutputSpace::Rec2020).0.round(),
            super::super::hue_of([0.2, 0.5, 0.9]).0.round()
        );
        assert_eq!(ColorRange::from_word("working"), Some(ColorRange::Working));
    }

    #[test]
    fn a_hue_is_shown_to_a_tenth_and_whole_in_a_mask_s_math() {
        assert_eq!(hue_shown(240.0), "240.0");
        assert_eq!(hue_shown(27.4), "27.4");
        assert_eq!(hue_shown(27.44), "27.4");
        assert_eq!(hue_shown(27.96), "28.0");
        assert_eq!(hue_shown(0.0), "0.0");
        assert_eq!(hue_shown(359.96), "0.0");
        assert_eq!(hue_shown(359.9), "359.9");
        assert_eq!(hue_in_math(240.0), "240");
        assert_eq!(hue_in_math(27.4), "27.4");
        assert_eq!(hue_in_math(359.96), "0");
        assert_eq!(hue_to_a_tenth(123.456), 123.5);
        assert_eq!(hue_to_a_tenth(359.9), 359.9);
    }

    /// Display P3's red primary is a little outside Rec. 2020, so a layer's
    /// color cannot hold P3's reds at full saturation: the nearest color it
    /// holds reads back up to a degree away. The hues from 18° to 359° read
    /// back.
    #[test]
    fn a_display_p3_red_at_full_saturation_reads_back_within_a_degree() {
        let space = OutputSpace::DisplayP3;
        let mut moved = 0;
        for tenths in 0..3600 {
            let hue = tenths as f32 / 10.0;
            let back = tone_in(color_from_tone_in(hue, 1.0, 1.0, space), space).0;
            let apart = ((back - hue + 180.0).rem_euclid(360.0) - 180.0).abs();
            assert!(apart < 1.0, "{hue} read back as {back}");
            if hue_shown(back) != hue_shown(hue) {
                assert!(!(18.0..=359.0).contains(&hue), "{hue} read back as {back}");
                moved += 1;
            }
        }
        assert!(
            moved > 0,
            "Rec. 2020 now holds Display P3's reds: drop this test"
        );
    }

    /// A hue set to a tenth of a degree is the hue the color reads back
    /// as, so a hue slider shows the number that was typed into it.
    #[test]
    fn a_hue_of_one_decimal_reads_back_from_the_color_it_set() {
        for space in [
            OutputSpace::Srgb,
            OutputSpace::DisplayP3,
            OutputSpace::AdobeRgb,
            OutputSpace::Rec2020,
        ] {
            for (saturation, value) in [
                (1.0, 1.0),
                (0.98, 1.0),
                (0.7, 0.9),
                (0.25, 0.5),
                (0.05, 0.2),
            ] {
                // Display P3's most saturated reds are a little outside
                // Rec. 2020, which a layer's color is kept in: see
                // `a_display_p3_red_at_full_saturation_reads_back_within_a_degree`.
                if space == OutputSpace::DisplayP3 && saturation == 1.0 {
                    continue;
                }
                for tenths in 0..3600 {
                    let hue = tenths as f32 / 10.0;
                    let color = color_from_tone_in(hue, saturation, value, space);
                    let back = tone_in(color, space).0;
                    assert_eq!(
                        hue_shown(back),
                        hue_shown(hue),
                        "{space:?}, saturation {saturation}, value {value}: {hue} read back as {back}"
                    );
                }
            }
        }
    }
}
