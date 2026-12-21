//! A pixel's color in CIE coordinates, and how far it is outside a color
//! space's gamut, for the loupe.

use crate::canvas::WORKING_SPACE;
use seiza_compose::space::{gamut_reach, OutputSpace};

/// How far past a gamut's edge a color may be and still count as inside,
/// as a share of its brightest channel: as the canvas's Gamut view has it
/// (`OUT_OF_GAMUT` in `studio/render/src/present.wgsl`).
pub const OUT_OF_GAMUT: f32 = 1.0 / 512.0;
/// The darkest light whose gamut is checked, as that view has it
/// (`GAMUT_FLOOR`): the sky's noise has colors no space holds, too dark to
/// see.
pub const GAMUT_FLOOR: f32 = 1.0 / 2048.0;

/// A color in CIE coordinates, for D65 white and a luminance of 1 at SDR
/// white.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cie {
    /// The chromaticity, CIE 1931 x and y.
    pub xy: [f32; 2],
    /// The luminance, CIE Y.
    pub luminance: f32,
    /// CIE 1976 L*, a* and b*.
    pub lab: [f32; 3],
}

fn apply(matrix: [[f32; 3]; 3], color: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * color[0] + row[1] * color[1] + row[2] * color[2])
}

/// A working-space pixel's linear light.
fn light(pixel: [f32; 3]) -> [f32; 3] {
    pixel.map(|value| OutputSpace::from(WORKING_SPACE).decode(value.max(0.0)))
}

/// The coordinates of `pixel`, in the working space. `None` for black,
/// which has no chromaticity, and for a value that is not a number.
pub fn cie(pixel: [f32; 3]) -> Option<Cie> {
    if pixel.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let to_xyz = WORKING_SPACE.to_xyz();
    let xyz = apply(to_xyz, light(pixel));
    let sum: f32 = xyz.iter().sum();
    if sum <= 0.0 {
        return None;
    }
    let white = apply(to_xyz, [1.0; 3]);
    // CIE 1976: a cube root, with a straight line near black.
    let bent = |part: f32| {
        const BEND: f32 = 6.0 / 29.0;
        if part > BEND.powi(3) {
            part.cbrt()
        } else {
            part / (3.0 * BEND * BEND) + 4.0 / 29.0
        }
    };
    let [x, y, z] = std::array::from_fn(|at| bent(xyz[at] / white[at]));
    Some(Cie {
        xy: [xyz[0] / sum, xyz[1] / sum],
        luminance: xyz[1],
        lab: [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)],
    })
}

/// How far `pixel`, in the working space, is past the edge of `space`'s
/// gamut, as a share of the way from gray to the edge: 0.08 for a color 8%
/// more saturated than the space holds. `None` for a color inside, or one
/// too dark to see.
pub fn past_gamut(pixel: [f32; 3], space: OutputSpace) -> Option<f32> {
    let light = light(pixel);
    let brightest = |light: [f32; 3]| light.into_iter().fold(0.0, f32::max);
    if brightest(light) <= GAMUT_FLOOR {
        return None;
    }
    let held = apply(space.from_xyz(), apply(WORKING_SPACE.to_xyz(), light));
    let least = held.into_iter().fold(f32::INFINITY, f32::min);
    (least < -OUT_OF_GAMUT * brightest(held))
        .then(|| (gamut_reach(held, space.luma_weights()) - 1.0).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(found: &[f32], set: &[f32], within: f32) {
        for (one, other) in found.iter().zip(set) {
            assert!((one - other).abs() < within, "{found:?} {set:?}");
        }
    }

    #[test]
    fn grays_are_at_d65_and_primaries_at_rec_2020_s() {
        let white = cie([1.0; 3]).expect("a color");
        near(&white.xy, &[0.3127, 0.3290], 2e-4);
        near(&white.lab, &[100.0, 0.0, 0.0], 0.01);
        assert!((white.luminance - 1.0).abs() < 1e-4);
        let gray = cie([0.5; 3]).expect("a color");
        near(&gray.xy, &[0.3127, 0.3290], 2e-4);
        // sRGB's middle gray.
        near(&gray.lab, &[53.39, 0.0, 0.0], 0.02);
        near(
            &cie([1.0, 0.0, 0.0]).expect("red").xy,
            &[0.708, 0.292],
            5e-4,
        );
        near(
            &cie([0.0, 1.0, 0.0]).expect("green").xy,
            &[0.170, 0.797],
            5e-4,
        );
        near(
            &cie([0.0, 0.0, 1.0]).expect("blue").xy,
            &[0.131, 0.046],
            5e-4,
        );
        assert_eq!(cie([0.0; 3]), None);
        assert_eq!(cie([f32::NAN, 0.1, 0.1]), None);
    }

    #[test]
    fn a_color_is_outside_the_spaces_that_lack_it() {
        let red = [1.0, 0.0, 0.0];
        assert!(past_gamut(red, OutputSpace::Srgb) > past_gamut(red, OutputSpace::DisplayP3));
        assert!(past_gamut(red, OutputSpace::DisplayP3).is_some());
        assert_eq!(past_gamut(red, OutputSpace::Rec2020), None);
        assert_eq!(past_gamut([0.5, 0.45, 0.4], OutputSpace::Srgb), None);
        // Display P3's own red is inside it, and outside sRGB.
        let p3 = seiza_compose::space::WorkingSpace::DisplayP3.convert(red, WORKING_SPACE);
        assert_eq!(past_gamut(p3, OutputSpace::DisplayP3), None);
        assert!(past_gamut(p3, OutputSpace::Srgb).is_some());
        // Too dark to see.
        assert_eq!(past_gamut([0.005, 0.0, 0.0], OutputSpace::Srgb), None);
    }
}
