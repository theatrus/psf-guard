//! Reading a picture's original, and the smaller image the Sky draws.

use image::{DynamicImage, ImageDecoder, ImageReader};
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
use std::path::Path;

/// The longest side of the image the Sky draws, in pixels.
const DRAWN_SIDE: u32 = 2560;
const JPEG_QUALITY: u8 = 88;

/// The kinds of file that can be a finished picture, by the extension a
/// file of theirs is kept with.
const KINDS: [(&str, &[&str]); 3] = [
    ("jpg", &["jpg", "jpeg"]),
    ("png", &["png"]),
    ("tif", &["tif", "tiff"]),
];

/// The extension a file called `name` is kept with. `None` when it is not a
/// JPEG, PNG or TIFF.
pub(crate) fn kept_extension(name: &str) -> Option<&'static str> {
    let extension = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    KINDS
        .iter()
        .find(|(_, names)| names.contains(&extension.as_str()))
        .map(|(kept, _)| *kept)
}

/// The media type of a file kept with `stored` as its name.
pub(crate) fn media_type(stored: &str) -> &'static str {
    match kept_extension(stored) {
        Some("jpg") => "image/jpeg",
        Some("png") => "image/png",
        Some("tif") => "image/tiff",
        _ => "application/octet-stream",
    }
}

/// A picture's own pixels, upright, with the color profile of its file.
pub(crate) struct Original {
    pub pixels: DynamicImage,
    profile: Option<Vec<u8>>,
}

pub(crate) fn original(path: &Path) -> Result<Original, String> {
    Ok(Original {
        pixels: seiza_image_io::open_raster(path)
            .map_err(|error| error.to_string())?
            .pixels,
        profile: profile(path),
    })
}

fn profile(path: &Path) -> Option<Vec<u8>> {
    ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?
        .icc_profile()
        .ok()
        .flatten()
}

/// The image the Sky draws.
pub(crate) struct Smaller {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Original {
    /// The size of the image the Sky draws.
    pub fn smaller_size(&self) -> (u32, u32) {
        let (width, height) = (self.pixels.width(), self.pixels.height());
        let longest = width.max(height);
        if longest <= DRAWN_SIDE {
            return (width, height);
        }
        let of = |side: u32| {
            ((f64::from(side) * f64::from(DRAWN_SIDE) / f64::from(longest)).round() as u32).max(1)
        };
        (of(width), of(height))
    }

    /// Draws the picture smaller, in sRGB.
    pub fn smaller(&self) -> Result<Smaller, String> {
        let (width, height) = self.smaller_size();
        let resized;
        let pixels = if (width, height) == (self.pixels.width(), self.pixels.height()) {
            &self.pixels
        } else {
            resized =
                self.pixels
                    .resize_exact(width, height, image::imageops::FilterType::CatmullRom);
            &resized
        };
        let rgb = match &self.profile {
            Some(profile) => in_srgb(pixels, profile).unwrap_or_else(|error| {
                tracing::warn!("A finished picture's color profile was not used: {error}");
                pixels.to_rgb8().into_raw()
            }),
            None => pixels.to_rgb8().into_raw(),
        };
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
            .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
            .map_err(|error| error.to_string())?;
        Ok(Smaller {
            jpeg,
            width,
            height,
        })
    }
}

/// `pixels` converted from the color space of `profile` to 8-bit sRGB.
fn in_srgb(pixels: &DynamicImage, profile: &[u8]) -> Result<Vec<u8>, String> {
    let failed = |error: moxcms::CmsError| error.to_string();
    let from = ColorProfile::new_from_slice(profile).map_err(failed)?;
    let (samples, layout) = match from.color_space {
        DataColorSpace::Rgb => (pixels.to_rgb16().into_raw(), Layout::Rgb),
        DataColorSpace::Gray => (pixels.to_luma16().into_raw(), Layout::Gray),
        other => return Err(format!("{other:?} is not RGB or gray")),
    };
    let mut converted = vec![0_u16; pixels.width() as usize * pixels.height() as usize * 3];
    from.create_transform_16bit(
        layout,
        &ColorProfile::new_srgb(),
        Layout::Rgb,
        TransformOptions::default(),
    )
    .map_err(failed)?
    .transform(&samples, &mut converted)
    .map_err(failed)?;
    Ok(converted
        .into_iter()
        .map(|sample| ((u32::from(sample) * 255 + 32_767) / 65_535) as u8)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;

    #[test]
    fn only_jpeg_png_and_tiff_files_are_kept() {
        assert_eq!(kept_extension("My picture.JPEG"), Some("jpg"));
        assert_eq!(kept_extension("a.b.tiff"), Some("tif"));
        assert_eq!(kept_extension("final.png"), Some("png"));
        for name in ["stack.fits", "stack.xisf", "png", "a.svg", ""] {
            assert_eq!(kept_extension(name), None, "{name}");
        }
        assert_eq!(media_type("original-3.tif"), "image/tiff");
    }

    #[test]
    fn the_image_drawn_is_smaller_and_keeps_its_shape() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("wide.png");
        image::RgbImage::from_pixel(5120, 1000, image::Rgb([10, 60, 200]))
            .save(&path)
            .unwrap();
        let smaller = original(&path).unwrap().smaller().unwrap();
        assert_eq!((smaller.width, smaller.height), (2560, 500));
        let drawn = image::load_from_memory(&smaller.jpeg).unwrap().to_rgb8();
        assert_eq!(drawn.dimensions(), (2560, 500));
        let pixel = drawn.get_pixel(1280, 250).0;
        assert!(pixel[2] > 190 && pixel[0] < 25, "{pixel:?}");
    }

    #[test]
    fn colors_of_a_wide_space_are_converted_to_srgb() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("p3.png");
        let mut encoder =
            image::codecs::png::PngEncoder::new(std::fs::File::create(&path).unwrap());
        encoder
            .set_icc_profile(ColorProfile::new_display_p3().encode().unwrap())
            .unwrap();
        encoder
            .write_image(
                &[200, 100, 100].repeat(64),
                8,
                8,
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        let smaller = original(&path).unwrap().smaller().unwrap();
        let pixel = *image::load_from_memory(&smaller.jpeg)
            .unwrap()
            .to_rgb8()
            .get_pixel(4, 4);
        // The same red needs larger numbers in the smaller space.
        assert!(pixel.0[0] > 205 && pixel.0[1] < 100, "{pixel:?}");
    }

    #[test]
    fn a_file_that_is_not_an_image_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("broken.jpg");
        std::fs::write(&path, b"not a picture").unwrap();
        assert!(original(&path).is_err());
    }
}
