//! The ICC profiles of the spaces a picture is written in, built with
//! Little CMS, so other programs read a file's colors as PSF Studio and PSF
//! Guard mean them. A TIFF, PNG or JPEG carries the profile of the
//! picture's Color space, which it is written in.

use lcms2::{CIExyY, CIExyYTRIPLE, Locale, Profile, Tag, TagSignature, ToneCurve, MLU};
use seiza_compose::space::OutputSpace;

/// The name of `space` as a person reads it.
pub fn space_name(space: OutputSpace) -> &'static str {
    psf_studio_core::color::space_name(space)
}

/// The ICC profile of `space`: its primaries, the D65 white every space
/// here shares, and its curve, the sRGB curve or, for Adobe RGB, a power
/// of 563/256. The primaries are read from Seiza's matrix for the space,
/// so a profile converts exactly as Seiza does. Little CMS writes the
/// adaptation to the D50 white ICC profiles are measured against.
///
/// A space's profile is the same bytes every time: its creation date is
/// fixed rather than the time it was built, so two files of one space
/// carry one profile.
pub fn profile(space: OutputSpace) -> Result<Vec<u8>, String> {
    let to_xyz = space.to_xyz();
    let primary = |channel: usize| {
        let [x, y, z] = [0, 1, 2].map(|row| f64::from(to_xyz[row][channel]));
        CIExyY {
            x: x / (x + y + z),
            y: y / (x + y + z),
            Y: 1.0,
        }
    };
    let primaries = CIExyYTRIPLE {
        Red: primary(0),
        Green: primary(1),
        Blue: primary(2),
    };
    let curve = match space {
        // Adobe RGB (1998)'s exponent, 2 51/256, with no linear part.
        OutputSpace::AdobeRgb => ToneCurve::new(563.0 / 256.0),
        // The sRGB curve, as ICC's parametric curve of type 4.
        _ => ToneCurve::new_parametric(4, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045])
            .map_err(|error| error.to_string())?,
    };
    let white = CIExyY {
        x: 0.3127,
        y: 0.3290,
        Y: 1.0,
    };
    let mut profile = Profile::new_rgb(&white, &primaries, &[&curve, &curve, &curve])
        .map_err(|error| error.to_string())?;
    let name = match space {
        // Rec. 2020 proper has a curve of its own; the working space keeps
        // its primaries on the sRGB curve, and a reader must know.
        OutputSpace::Rec2020 => "Rec. 2020 primaries, sRGB curve",
        other => space_name(other),
    };
    let mut description = MLU::new(1);
    description.set_text_ascii(name, Locale::none());
    profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description));
    let mut icc = profile.icc().map_err(|error| error.to_string())?;
    if icc.len() < 128 {
        return Err("Little CMS wrote a profile shorter than its header".to_string());
    }
    // The header's creation date and time, as six big-endian numbers, and
    // the profile ID, a digest that covers the date: zero says it was not
    // worked out.
    let created: [u16; 6] = [2026, 12, 10, 0, 0, 0];
    for (at, value) in created.iter().enumerate() {
        icc[24 + at * 2..26 + at * 2].copy_from_slice(&value.to_be_bytes());
    }
    icc[84..100].fill(0);
    Ok(icc)
}

/// A file's colors as a FITS or XISF keyword, `COLORSPC`, which names the
/// space its samples are in: neither format carries an ICC profile here.
pub const SPACE_KEYWORD: &str = "COLORSPC";

#[cfg(test)]
mod tests {
    use super::*;
    use lcms2::{Intent, PixelFormat, Transform};
    use seiza_compose::space::WorkingSpace;

    /// A profile holds no time it was built at.
    #[test]
    fn a_space_s_profile_is_the_same_bytes_every_time() {
        for space in OutputSpace::ALL {
            let first = profile(space).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1100));
            assert_eq!(profile(space).unwrap(), first, "{space}");
            // Little CMS still reads it.
            Profile::new_icc(&first).unwrap();
        }
    }

    /// Every profile converts between spaces as Seiza does: Little CMS,
    /// reading two profiles, and Seiza's own matrices agree on colors in
    /// and out of each space.
    #[test]
    fn a_space_s_profile_converts_as_seiza_does() {
        let profiles: Vec<Profile> = OutputSpace::ALL
            .iter()
            .map(|space| Profile::new_icc(&profile(*space).unwrap()).unwrap())
            .collect();
        let colors = [
            [1.0, 1.0, 1.0],
            [0.8, 0.3, 0.1],
            [0.2, 0.6, 0.9],
            [0.5, 0.5, 0.5],
        ];
        for (from, source) in OutputSpace::ALL.iter().zip(&profiles) {
            for (to, target) in OutputSpace::ALL.iter().zip(&profiles) {
                let transform: Transform<[f32; 3], [f32; 3]> = Transform::new(
                    source,
                    PixelFormat::RGB_FLT,
                    target,
                    PixelFormat::RGB_FLT,
                    Intent::RelativeColorimetric,
                )
                .unwrap();
                let mut engine = [[0.0f32; 3]; 4];
                transform.transform_pixels(&colors, &mut engine);
                for (color, engine) in colors.iter().zip(engine) {
                    let seiza = seiza_convert(*color, *from, *to);
                    for channel in 0..3 {
                        // Colors outside the target are out of range for
                        // the engine's encoded floats too: compare inside.
                        if !(0.0..=1.0).contains(&seiza[channel]) {
                            continue;
                        }
                        assert!(
                            (engine[channel] - seiza[channel]).abs() < 0.003,
                            "{from} to {to}: {color:?} became {engine:?}, Seiza {seiza:?}"
                        );
                    }
                }
            }
        }
    }

    /// `color`, encoded in `from`, encoded in `to`, by Seiza's matrices
    /// and curves, without bringing it into the target's gamut.
    fn seiza_convert(color: [f32; 3], from: OutputSpace, to: OutputSpace) -> [f32; 3] {
        let light = color.map(|value| from.decode(value));
        let xyz = multiply(from.to_xyz(), light);
        multiply(to.from_xyz(), xyz).map(|value| to.encode(value))
    }

    fn multiply(matrix: [[f32; 3]; 3], color: [f32; 3]) -> [f32; 3] {
        matrix.map(|row| row[0] * color[0] + row[1] * color[1] + row[2] * color[2])
    }

    #[test]
    fn the_working_space_s_profile_says_its_curve() {
        let icc = profile(WorkingSpace::Rec2020.into()).unwrap();
        let read = Profile::new_icc(&icc).unwrap();
        assert_eq!(
            read.info(lcms2::InfoType::Description, Locale::none()),
            Some("Rec. 2020 primaries, sRGB curve".to_string())
        );
    }
}
