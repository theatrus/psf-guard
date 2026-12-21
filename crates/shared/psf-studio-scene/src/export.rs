//! What an export of a picture is made with, apart from the render itself:
//! the region it covers, the file's name and format, the file written beside
//! its place and moved into it, and the small preview of the picture.
//!
//! Seiza renders the picture (`seiza_compose::render::render_image`) and
//! writes the file (`seiza_image_io`).

use crate::canvas::WORKING_SPACE;
use crate::store_tiles::StoreSource;
use rayon::prelude::*;
use seiza_compose::picture::Picture;
use seiza_compose::render::{render_image, RenderOptions};
use seiza_compose::space::{Intent, OutputSpace};
use seiza_compose::ReferenceRegion;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The formats an export writes, by extension, with their names.
pub const EXPORT_FORMATS: [(&str, &str); 6] = [
    ("tif", "TIFF"),
    ("png", "PNG"),
    ("jpg", "JPEG"),
    ("avif", "AVIF"),
    ("fits", "FITS"),
    ("xisf", "XISF"),
];

/// `path` written in `format`: a name the save panel returned with no
/// format's extension takes `format`'s, and one the panel gave a second
/// extension, such as `Iris.avif.tif`, keeps the one chosen.
pub fn with_format(mut path: PathBuf, format: &str) -> PathBuf {
    let known = |extension: &str| {
        EXPORT_FORMATS
            .iter()
            .any(|(known, _)| known.eq_ignore_ascii_case(extension))
            || extension.eq_ignore_ascii_case("tiff")
            || extension.eq_ignore_ascii_case("jpeg")
    };
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned());
    let inner = path
        .file_stem()
        .map(Path::new)
        .and_then(Path::extension)
        .map(|inner| inner.to_string_lossy().into_owned());
    match (extension, inner) {
        (Some(outer), Some(inner))
            if known(&outer)
                && inner.eq_ignore_ascii_case(format)
                && !outer.eq_ignore_ascii_case(format) =>
        {
            path.set_extension("");
            path
        }
        (Some(extension), _) if known(&extension) => path,
        _ => {
            let mut name = path
                .file_name()
                .map(|name| name.to_os_string())
                .unwrap_or_default();
            name.push(format!(".{format}"));
            path.set_file_name(name);
            path
        }
    }
}

/// `rect`, as x, y, width and height, kept within a document of `size`.
pub fn within(rect: [u32; 4], size: (u32, u32)) -> ReferenceRegion {
    let x = rect[0].min(size.0.saturating_sub(1));
    let y = rect[1].min(size.1.saturating_sub(1));
    ReferenceRegion {
        x: x as usize,
        y: y as usize,
        width: rect[2].clamp(1, size.0 - x) as usize,
        height: rect[3].clamp(1, size.1 - y) as usize,
    }
}

/// Moves a file written beside its place into place, or removes it when
/// writing or moving failed.
pub fn finish_written(
    saved: Result<(), String>,
    written: &Path,
    path: &Path,
) -> Result<(), String> {
    let moved = saved.and_then(|()| {
        std::fs::rename(written, path).map_err(|error| {
            format!(
                "the file was written but not moved to {}: {error}",
                path.display()
            )
        })
    });
    if moved.is_err() {
        let _ = std::fs::remove_file(written);
    }
    moved
}

/// A hidden file beside `path` to write an export to before it is renamed
/// into place: `.<name>.<random>.<extension>`, with the extension kept so
/// the writer picks the same format.
pub fn temporary_beside(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let random = uuid::Uuid::new_v4().simple().to_string();
    let mut name = format!(".{stem}.{}", &random[..8]);
    if let Some(extension) = path.extension() {
        name.push('.');
        name.push_str(&extension.to_string_lossy());
    }
    path.with_file_name(name)
}

/// Interleaved RGB in the working space, written in `space`: its
/// primaries, as the canvas maps a picture to a display, and its curve. A
/// color the space cannot hold keeps its luminance and hue.
pub fn for_display(rgb: &[f32], space: OutputSpace) -> Vec<f32> {
    in_space(rgb, space, Intent::Relative)
}

/// [`for_display`], with a color `space` cannot hold brought inside it as
/// `intent` does.
pub fn in_space(rgb: &[f32], space: OutputSpace, intent: Intent) -> Vec<f32> {
    mapped(rgb, |pixel| WORKING_SPACE.map_to_with(pixel, space, intent))
}

/// Interleaved RGB with `map` applied to each pixel, on the threads of the
/// rayon pool this is called in.
fn mapped(rgb: &[f32], map: impl Fn([f32; 3]) -> [f32; 3] + Sync) -> Vec<f32> {
    /// Pixels to a piece of work: enough that handing it out costs little.
    const PIECE: usize = 16 * 1024;
    let mut out = rgb.as_chunks::<3>().0.to_vec();
    out.par_chunks_mut(PIECE).for_each(|piece| {
        for pixel in piece {
            *pixel = map(*pixel);
        }
    });
    out.into_flattened()
}

/// The long side of a preview, in pixels.
pub const PREVIEW_SIDE: usize = 1024;

/// Writes a small sRGB PNG of interleaved RGB in the working space: each
/// preview pixel the mean of the pixels under it. An HDR picture's values
/// above SDR white, up to `peak`, roll off into the top of the range, so
/// the rest looks as it does on an SDR display.
pub fn write_preview(
    path: &Path,
    width: usize,
    height: usize,
    rgb: &[f32],
    peak: f32,
) -> Result<(), String> {
    write_preview_of_side(path, width, height, rgb, peak, PREVIEW_SIDE)
}

/// [`write_preview`] with at most `side` pixels on the long side, and
/// never more than the picture has: PSF Guard's server writes the sizes
/// its pages show with this.
pub fn write_preview_of_side(
    path: &Path,
    width: usize,
    height: usize,
    rgb: &[f32],
    peak: f32,
    side: usize,
) -> Result<(), String> {
    let (small_width, small_height) = preview_size(width, height, side);
    let mut sums = vec![0.0_f64; small_width * small_height * 3];
    let mut counts = vec![0_u32; small_width * small_height];
    for y in 0..height {
        let row = y * small_height / height;
        for x in 0..width {
            let at = row * small_width + x * small_width / width;
            counts[at] += 1;
            for channel in 0..3 {
                sums[at * 3 + channel] += f64::from(rgb[(y * width + x) * 3 + channel]);
            }
        }
    }
    let means: Vec<f32> = sums
        .iter()
        .enumerate()
        .map(|(at, sum)| roll_off((sum / f64::from(counts[at / 3].max(1))) as f32, peak))
        .collect();
    let bytes: Vec<u8> = for_display(&means, OutputSpace::Srgb)
        .iter()
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    let file = std::fs::File::create(path).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(
        std::io::BufWriter::new(file),
        small_width as u32,
        small_height as u32,
    );
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    // The preview is sRGB, and says so.
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&bytes))
        .map_err(|error| error.to_string())
}

/// Where a preview's highlights start to roll off.
const PREVIEW_KNEE: f32 = 0.8;

/// A value as a preview shows it: unchanged up to the knee; above it, a
/// curve that flattens as it rises and reaches 1 at `peak`.
pub(crate) fn roll_off(value: f32, peak: f32) -> f32 {
    if value <= PREVIEW_KNEE || peak <= 1.0 {
        return value.min(1.0);
    }
    let room = 1.0 - PREVIEW_KNEE;
    // Exponential approach to 1; scaled so the peak lands at 1 - 1/e^k,
    // then stretched to reach 1 exactly.
    let span = (peak - PREVIEW_KNEE).max(f32::EPSILON);
    let k = span / room;
    let reach = 1.0 - (-k).exp();
    let over = value.min(peak) - PREVIEW_KNEE;
    PREVIEW_KNEE + room * (1.0 - (-over / room).exp()) / reach
}

/// A preview's size: the picture's shape, at most `side` on its long side,
/// and never larger than the picture.
pub fn preview_size(width: usize, height: usize, side: usize) -> (usize, usize) {
    let long = width.max(height).max(1);
    if long <= side {
        return (width.max(1), height.max(1));
    }
    ((width * side / long).max(1), (height * side / long).max(1))
}

/// A path's extension, in lower case.
pub fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

/// Writes interleaved RGB to `path` in the format its extension names,
/// through Seiza: TIFF or PNG at 16 bits per channel, kept within 0 to 1,
/// with `profile` embedded when there is one, or FITS or XISF as 32-bit
/// floats as they are, FITS rows top-down, with `headers`. A pixel no input
/// covers is written as black.
pub fn save(
    path: &Path,
    width: usize,
    height: usize,
    rgb: &[f32],
    profile: Option<&[u8]>,
    headers: &[seiza_fits::WriteHeaderCard],
) -> Result<(), String> {
    let rgb: Vec<f32> = rgb
        .iter()
        .map(|value| if value.is_finite() { *value } else { 0.0 })
        .collect();
    seiza_image_io::save_f32_with_profile(
        path,
        width,
        height,
        seiza_fits::F32ImageData::RgbInterleaved(&rgb),
        &seiza_image_io::SaveOptions {
            fits_top_down: true,
            headers,
            ..Default::default()
        },
        profile,
    )
    .map_err(|error| error.to_string())
}

/// A file's colors as a FITS or XISF keyword, `COLORSPC`, which names the
/// space its samples are in: neither format carries an ICC profile here.
pub const SPACE_KEYWORD: &str = "COLORSPC";

/// The card that names the space a FITS or XISF file's color samples are
/// in, [`SPACE_KEYWORD`]: neither carries an ICC profile.
pub fn space_card(space: OutputSpace) -> seiza_fits::WriteHeaderCard {
    seiza_fits::WriteHeaderCard::new(
        SPACE_KEYWORD,
        seiza_fits::HeaderValue::String(space.as_word().into()),
    )
    .with_comment(match space {
        OutputSpace::Rec2020 => "Rec. 2020 primaries, sRGB curve, D65 white",
        OutputSpace::DisplayP3 => "Display P3 primaries, sRGB curve, D65 white",
        OutputSpace::Srgb => "sRGB primaries and curve, D65 white",
        OutputSpace::AdobeRgb => "Adobe RGB (1998) primaries and curve, D65 white",
    })
}

/// Interleaved RGB in the working space with every color brought inside
/// `space`'s gamut, as [`in_space`] brings it, and kept in the working
/// space: for a file whose format holds only the working space's
/// primaries, such as an HDR AVIF.
pub fn within_space(rgb: &[f32], space: OutputSpace, intent: Intent) -> Vec<f32> {
    let into = multiply(space.from_xyz(), WORKING_SPACE.to_xyz());
    let back = multiply(WORKING_SPACE.from_xyz(), space.to_xyz());
    let weights = space.luma_weights();
    let source_weights = WORKING_SPACE.luma_weights();
    mapped(rgb, |pixel| {
        let light = pixel.map(|value| seiza_compose::tone::extended_srgb_decode(value.max(0.0)));
        let inside = seiza_compose::space::bring_inside(
            apply(into, light),
            weights,
            intent,
            light,
            source_weights,
        );
        apply(back, inside).map(|light| seiza_compose::tone::extended_srgb_encode(light.max(0.0)))
    })
}

/// The matrix that applies `b`, then `a`.
fn multiply(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| (0..3).map(|at| a[row][at] * b[at][column]).sum())
    })
}

fn apply(matrix: [[f32; 3]; 3], light: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * light[0] + row[1] * light[1] + row[2] * light[2])
}

/// How a rendered picture is written as a file.
#[derive(Clone, Copy)]
pub struct WriteFile {
    /// Whether a TIFF holds 32-bit floats, with every value as it is, in
    /// place of 16 bits within 0 to 1.
    pub tiff_float: bool,
    /// Whether a JPEG of an HDR picture is its SDR rendition alone. With
    /// this off, such a JPEG also carries a gain map, which an HDR reader
    /// shows the picture's highlights above SDR white with.
    pub jpeg_sdr_only: bool,
    /// The picture's Color space. A PNG, JPEG or TIFF is written in it,
    /// with its ICC profile; a FITS or XISF in it, naming it in a
    /// `COLORSPC` card. An HDR AVIF holds Rec. 2020's primaries, which its
    /// readers expect, with every color brought inside this space.
    pub space: OutputSpace,
    /// How a color outside `space` is brought inside it.
    pub intent: Intent,
    /// The long side of the file in pixels, for a copy smaller than the
    /// picture ([`smaller`]). `None` writes the picture's own size.
    pub long_side: Option<usize>,
}

impl Default for WriteFile {
    /// 16-bit TIFFs, JPEGs with a gain map for HDR, and every file in
    /// Display P3, the space of Apple's displays and most wide-gamut ones,
    /// with the relative intent.
    fn default() -> Self {
        Self {
            tiff_float: false,
            jpeg_sdr_only: false,
            space: OutputSpace::DisplayP3,
            intent: Intent::Relative,
            long_side: None,
        }
    }
}

/// The sharpening a smaller copy gets. Making a picture smaller blurs it
/// a little, as several of its pixels become one.
const SMALLER_SHARPENING: seiza_compose::sharpen::UnsharpMask =
    seiza_compose::sharpen::UnsharpMask {
        amount: 0.4,
        radius: 0.7,
        threshold: 0.0,
        masking: 0.0,
    };

/// `image` made smaller, so its long side is `long_side` pixels, and
/// sharpened a little when it is in color. Each pixel is the mean of the
/// picture's pixels it covers. `peak` is the brightest value the picture
/// holds. `None` when the picture is no larger than that.
pub fn smaller(
    image: &seiza_compose::LinearImage,
    peak: f32,
    gray: bool,
    long_side: usize,
) -> Result<Option<seiza_compose::LinearImage>, String> {
    let (width, height) = preview_size(image.width, image.height, long_side.max(1));
    if (width, height) == (image.width, image.height) {
        return Ok(None);
    }
    let channels = image.channels;
    // Along the rows, then along the columns.
    let mut narrow = vec![0.0_f32; width * image.height * channels];
    narrow
        .par_chunks_mut(width * channels)
        .zip(image.data.par_chunks(image.width * channels))
        .for_each(|(to, from)| {
            for (x, pixel) in to.chunks_mut(channels).enumerate() {
                for (at, share) in covered(x, width, image.width) {
                    for (channel, sample) in pixel.iter_mut().enumerate() {
                        *sample += share * from[at * channels + channel];
                    }
                }
            }
        });
    let mut data = vec![0.0_f32; width * height * channels];
    data.par_chunks_mut(width * channels)
        .enumerate()
        .for_each(|(y, to)| {
            for (at, share) in covered(y, height, image.height) {
                let row = &narrow[at * width * channels..(at + 1) * width * channels];
                for (sample, from) in to.iter_mut().zip(row) {
                    *sample += share * from;
                }
            }
        });
    let made = seiza_compose::LinearImage::new(width, height, channels, data)
        .map_err(|error| error.to_string())?;
    if gray || channels != 3 {
        return Ok(Some(made));
    }
    sharpened(&made, peak).map(Some)
}

/// The pixels of a line of `from` that pixel `at` of a line of `to` fewer
/// pixels covers, each with the share of the pixel it is.
fn covered(at: usize, to: usize, from: usize) -> impl Iterator<Item = (usize, f32)> {
    let scale = from as f64 / to as f64;
    let (start, end) = (at as f64 * scale, (at + 1) as f64 * scale);
    (start as usize..(end.ceil() as usize).min(from)).map(move |pixel| {
        let inside = end.min((pixel + 1) as f64) - start.max(pixel as f64);
        (pixel, (inside.max(0.0) / scale) as f32)
    })
}

/// `image`, red, green and blue in the working space, with
/// [`SMALLER_SHARPENING`]: Seiza draws the step.
fn sharpened(
    image: &seiza_compose::LinearImage,
    peak: f32,
) -> Result<seiza_compose::LinearImage, String> {
    use seiza_compose::picture::{
        Blend, FinishKind, FinishStep, InputRead, Layer, LayerKind, Transfer,
    };
    let (width, height) = (image.width, image.height);
    let planes = (0..3)
        .map(|channel| {
            let plane = image
                .data
                .iter()
                .skip(channel)
                .step_by(3)
                .copied()
                .collect();
            seiza_compose::LinearImage::new(width, height, 1, plane)
                .map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<_>, String>>()?;
    let picture = Picture {
        layers: (0..3)
            .map(|channel| {
                let mut color = [0.0; 3];
                color[channel] = 1.0;
                Layer {
                    blend: Blend::Add,
                    ..Layer::new(LayerKind::Input {
                        read: InputRead::new(channel, Transfer::identity()),
                        color,
                        curve: 0.0,
                    })
                }
            })
            .collect(),
        finish: vec![FinishStep {
            kind: FinishKind::Unsharp(SMALLER_SHARPENING),
            opacity: 1.0,
            mask: None,
            range: None,
        }],
        space: WORKING_SPACE,
        headroom: peak.max(1.0).log2(),
        ..Default::default()
    };
    let source = seiza_compose::render::ImageSource::new(planes.iter().collect())
        .map_err(|error| error.to_string())?;
    let whole = ReferenceRegion {
        x: 0,
        y: 0,
        width,
        height,
    };
    render_image(&picture, &source, whole, &RenderOptions::default())
        .map_err(|error| error.to_string())
}

/// Writes a rendered picture to `path`, in the format its extension names:
/// TIFF at 16 bits or as 32-bit floats, PNG at 16 bits, JPEG at 8 bits
/// (with a gain map for an HDR picture, unless `how.jpeg_sdr_only`), AVIF
/// as HDR (with the `avif` feature), or FITS or XISF as 32-bit floats. Its
/// colors are in `how.space`, as `how.intent` brings them there. Every
/// color file says what space it is in: a TIFF, PNG or JPEG with an ICC
/// profile, a FITS or XISF with a `COLORSPC` card, and an AVIF with its
/// own color tags. A gray picture is written with one channel where the
/// format has one. The file is written beside its place and renamed over
/// it, so a write that fails leaves no part of a file there.
///
/// PSF Studio's export and PSF Guard's server both write a picture's file
/// with this.
pub fn write_file(
    rendered: &crate::render::Rendered,
    path: &Path,
    how: &WriteFile,
) -> Result<(), String> {
    let made = match how.long_side {
        Some(side) => smaller(&rendered.image, rendered.peak, rendered.gray, side)?,
        None => None,
    };
    let image = made.as_ref().unwrap_or(&rendered.image);
    let (width, height) = (image.width, image.height);
    let written = temporary_beside(path);
    let format = extension(path);
    let tiff = matches!(format.as_deref(), Some("tif" | "tiff"));
    // A gray picture's red, which its green and blue repeat.
    let mono: Option<Vec<f32>> = (rendered.gray && image.channels == 3).then(|| {
        image
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect()
    });
    let one_channel = matches!(
        format.as_deref(),
        Some("tif" | "tiff" | "fits" | "fit" | "xisf")
    );
    if let (Some(mono), true) = (&mono, one_channel) {
        let data = seiza_fits::F32ImageData::Mono(mono);
        let saved = if how.tiff_float && tiff {
            seiza_image_io::save_float_tiff(&written, width, height, data, None)
                .map_err(|error| error.to_string())
        } else {
            seiza_image_io::save_f32_with_profile(
                &written,
                width,
                height,
                data,
                &seiza_image_io::SaveOptions {
                    fits_top_down: true,
                    ..Default::default()
                },
                None,
            )
            .map_err(|error| error.to_string())
        };
        return finish_written(saved, &written, path);
    }
    let profile_of = psf_studio_core::icc::profile;
    let saved = match format.as_deref() {
        Some("avif") => save_hdr_avif(
            &written,
            width,
            height,
            &within_space(&image.data, how.space, how.intent),
        ),
        Some("tif" | "tiff") => profile_of(how.space).and_then(|profile| {
            let shown = in_space(&image.data, how.space, how.intent);
            if how.tiff_float {
                // Every value as it is, HDR's above 1 included.
                seiza_image_io::save_float_tiff(
                    &written,
                    width,
                    height,
                    seiza_fits::F32ImageData::RgbInterleaved(&shown),
                    Some(&profile),
                )
                .map_err(|error| error.to_string())
            } else {
                save(&written, width, height, &shown, Some(&profile), &[])
            }
        }),
        Some("jpg" | "jpeg") => profile_of(how.space).and_then(|profile| {
            let shown = in_space(&image.data, how.space, how.intent);
            save_jpeg(
                &written,
                (width, height),
                &shown,
                rendered.peak > 1.0,
                how.jpeg_sdr_only,
                (how.space, &profile),
            )
        }),
        Some("png") => profile_of(how.space).and_then(|profile| {
            let shown = in_space(&image.data, how.space, how.intent);
            save(&written, width, height, &shown, Some(&profile), &[])
        }),
        _ => save(
            &written,
            width,
            height,
            &in_space(&image.data, how.space, how.intent),
            None,
            &[space_card(how.space)],
        ),
    };
    finish_written(saved, &written, path)
}

/// The quality PSF Studio's JPEGs are written at, from 1 to 100.
pub const JPEG_QUALITY: u8 = 90;

/// Writes `shown`, interleaved RGB on `space`'s curve where 1 is SDR
/// white, as a JPEG with `profile`, the space's, embedded.
///
/// A picture that is not HDR is written as it is. An HDR picture is
/// written as the SDR rendition Seiza makes of it, which is the same
/// beneath four fifths of SDR white and compresses what is brighter
/// under white with each pixel's hue kept. Unless `sdr_only`, the JPEG
/// also carries a gain map, with which an HDR reader shows the picture as
/// it is. A gain map's base is on the sRGB curve, so a JPEG in Adobe RGB,
/// whose curve differs, is the SDR rendition alone.
pub fn save_jpeg(
    path: &Path,
    (width, height): (usize, usize),
    shown: &[f32],
    hdr: bool,
    sdr_only: bool,
    (space, profile): (OutputSpace, &[u8]),
) -> Result<(), String> {
    let options = seiza_image_io::JpegOptions {
        quality: JPEG_QUALITY,
        profile: Some(profile),
    };
    if !hdr {
        return seiza_image_io::save_jpeg(path, width, height, shown, &options)
            .map_err(|error| error.to_string());
    }
    let linear: Vec<f32> = shown
        .iter()
        .map(|value| space.decode(value.max(0.0)))
        .collect();
    if sdr_only || space.working().is_none() {
        let rendition: Vec<f32> = seiza_image_io::SdrRendition::of(&linear)
            .sdr
            .into_iter()
            .map(|light| space.encode(light))
            .collect();
        return seiza_image_io::save_jpeg(path, width, height, &rendition, &options)
            .map_err(|error| error.to_string());
    }
    seiza_image_io::save_gain_map_jpeg(
        path,
        width,
        height,
        &linear,
        &seiza_image_io::GainMapJpegOptions {
            base: options,
            ..Default::default()
        },
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

/// Writes interleaved RGB in the working space, where 1 is SDR white, as
/// an HDR AVIF. The working space has Rec. 2020's primaries, so decoding
/// its extended sRGB curve gives the linear Rec. 2020 light the writer
/// takes.
#[cfg(feature = "avif")]
pub fn save_hdr_avif(path: &Path, width: usize, height: usize, rgb: &[f32]) -> Result<(), String> {
    let linear: Vec<f32> = rgb
        .iter()
        .map(|value| seiza_compose::tone::extended_srgb_decode(value.max(0.0)))
        .collect();
    seiza_image_io::save_hdr_avif(
        path,
        width,
        height,
        &linear,
        &seiza_image_io::HdrAvifOptions::default(),
    )
    .map_err(|error| error.to_string())
}

/// Without the `avif` feature, an AVIF is refused.
#[cfg(not(feature = "avif"))]
pub fn save_hdr_avif(_: &Path, _: usize, _: usize, _: &[f32]) -> Result<(), String> {
    Err("this build does not write AVIF".to_string())
}

/// How far Seiza's CPU render of the combined picture is from the canvas's
/// samples of the same patches, as JSON. The CPU renders all of `region`,
/// as the canvas draws the patches from the tiles around them.
pub fn parity(
    combined: &Picture,
    store: &Path,
    planes: &[Arc<crate::derived::DerivedPlane>],
    region: ReferenceRegion,
    patches: &[[u32; 2]],
    size: u32,
    gpu: &[f32],
) -> Result<String, String> {
    let (store, _) = crate::store_tiles::open_store(store)?;
    let source = StoreSource::new(store).with_planes(planes.to_vec());
    let image = render_image(combined, &source, region, &RenderOptions::default())
        .map_err(|error| error.to_string())?;
    let size = size as usize;
    let mut differences = Vec::with_capacity(gpu.len());
    for (index, origin) in patches.iter().enumerate() {
        let start = index * size * size * 3;
        let canvas = gpu
            .get(start..start + size * size * 3)
            .ok_or("the canvas gave fewer samples than the patches")?;
        for row in 0..size {
            let y = origin[1] as usize + row - region.y;
            let x = origin[0] as usize - region.x;
            let from = (y * region.width + x) * 3;
            let cpu = image
                .data
                .get(from..from + size * 3)
                .ok_or("a patch lies outside the picture")?;
            let line = &canvas[row * size * 3..(row + 1) * size * 3];
            differences.extend(cpu.iter().zip(line).map(|(a, b)| (a - b).abs()));
        }
    }
    differences.sort_by(f32::total_cmp);
    let at = |share: f64| differences[((differences.len() - 1) as f64 * share) as usize];
    let mean = differences
        .iter()
        .map(|value| f64::from(*value))
        .sum::<f64>()
        / differences.len().max(1) as f64;
    Ok(format!(
        "{{\"samples\": {}, \"mean\": {mean:e}, \"median\": {:e}, \"p99\": {:e}, \"p999\": {:e}, \"max\": {:e}}}\n",
        differences.len(),
        at(0.5),
        at(0.99),
        at(0.999),
        at(1.0)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_is_written_beside_its_place_with_its_extension() {
        let path = Path::new("/pictures/M31 final.TIF");
        let written = temporary_beside(path);
        assert_eq!(written.parent(), path.parent());
        let name = written.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(".M31 final."), "{name}");
        assert_eq!(extension(&written).as_deref(), Some("tif"));
        assert_ne!(temporary_beside(path), written);
        assert_eq!(
            written
                .with_extension("")
                .extension()
                .map(|random| random.len()),
            Some(8)
        );
    }

    #[test]
    fn a_smaller_copy_is_the_picture_s_mean_sharpened_a_little() {
        let image = |width: usize, height: usize, of: fn(usize, usize) -> f32| {
            let data = (0..width * height)
                .flat_map(|at| {
                    let value = of(at % width, at / width);
                    [value, value * 0.5, value * 0.25]
                })
                .collect();
            seiza_compose::LinearImage::new(width, height, 3, data).unwrap()
        };
        // One color everywhere stays that color, whatever the scale.
        let plain = image(301, 200, |_, _| 0.4);
        let small = smaller(&plain, 1.0, false, 100).unwrap().unwrap();
        assert_eq!((small.width, small.height), (100, 66));
        for pixel in small.data.chunks(3) {
            for (sample, right) in pixel.iter().zip([0.4, 0.2, 0.1]) {
                assert!((sample - right).abs() < 1e-5, "{pixel:?}");
            }
        }
        // A picture no larger than asked for is written as it is.
        assert!(smaller(&plain, 1.0, false, 301).unwrap().is_none());
        // An edge is steeper than the mean leaves it, and no brighter or
        // darker than the picture is.
        let edge = image(400, 100, |x, _| {
            0.2 + 0.6 / (1.0 + (-(x as f32 - 200.0) / 3.0).exp())
        });
        let color = smaller(&edge, 1.0, false, 100).unwrap().unwrap();
        let gray = smaller(&edge, 1.0, true, 100).unwrap().unwrap();
        let rise = |image: &seiza_compose::LinearImage| {
            let row = &image.data[12 * 300..13 * 300];
            row[50 * 3] - row[49 * 3]
        };
        assert!(
            rise(&color) > 1.02 * rise(&gray),
            "{} {}",
            rise(&color),
            rise(&gray)
        );
        assert!(color
            .data
            .iter()
            .all(|sample| (0.0..=0.801).contains(sample)));
        // Values above SDR white stay above it.
        let bright = image(200, 200, |_, _| 3.0);
        let small = smaller(&bright, 4.0, false, 50).unwrap().unwrap();
        assert!((small.data[0] - 3.0).abs() < 1e-3, "{}", small.data[0]);
    }

    #[test]
    fn a_preview_is_the_picture_scaled_to_its_long_side() {
        assert_eq!(preview_size(6248, 4176, PREVIEW_SIDE), (1024, 684));
        assert_eq!(preview_size(4176, 6248, PREVIEW_SIDE), (684, 1024));
        assert_eq!(preview_size(300, 200, PREVIEW_SIDE), (300, 200));
        assert_eq!(preview_size(6248, 4176, 2048), (2048, 1368));
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("preview.png");
        // Gray at 0.5, and an HDR highlight at the peak of 8.
        let mut rgb = vec![0.5_f32; 2048 * 1024 * 3];
        rgb[..3].copy_from_slice(&[8.0, 8.0, 8.0]);
        write_preview(&path, 2048, 1024, &rgb, 8.0).unwrap();
        let decoder =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut bytes = vec![
            0;
            reader
                .output_buffer_size()
                .expect("the PNG frame fits in memory")
        ];
        let info = reader.next_frame(&mut bytes).unwrap();
        assert_eq!((info.width, info.height), (1024, 512));
        // The gray stays as an SDR display shows it; the corner averages
        // one highlight with three grays.
        let gray = bytes[3 * 600];
        assert!((gray as i32 - 128).abs() <= 3, "{gray}");
        assert!(bytes[0] > gray, "{} {gray}", bytes[0]);
        // The roll-off keeps SDR values, reaches 1 at the peak, and rises.
        assert_eq!(roll_off(0.5, 8.0), 0.5);
        assert!((roll_off(8.0, 8.0) - 1.0).abs() < 1e-5);
        assert!(roll_off(1.0, 8.0) > roll_off(0.9, 8.0));
        assert!(roll_off(2.0, 8.0) < 1.0);
        assert_eq!(roll_off(1.5, 1.0), 1.0);
    }

    #[test]
    fn an_export_name_keeps_the_chosen_format() {
        let path = |name: &str| PathBuf::from(format!("/pictures/{name}"));
        assert_eq!(with_format(path("Iris.avif"), "avif"), path("Iris.avif"));
        // A name typed without an extension takes the chosen format's.
        assert_eq!(with_format(path("Iris"), "avif"), path("Iris.avif"));
        assert_eq!(with_format(path("Iris v2"), "tif"), path("Iris v2.tif"));
        // A second extension the save panel added goes.
        assert_eq!(
            with_format(path("Iris.avif.tif"), "avif"),
            path("Iris.avif")
        );
        // An extension a person typed wins over the chosen format.
        assert_eq!(with_format(path("Iris.png"), "avif"), path("Iris.png"));
        assert_eq!(with_format(path("Iris.tiff"), "tif"), path("Iris.tiff"));
    }

    #[test]
    fn a_tiff_keeps_sixteen_bits() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("picture.tif");
        // Two values one 16-bit step apart, which 8 bits could not tell apart.
        let step = 1.0 / 65535.0;
        let rgb = [0.5, 0.5, 0.5, 0.5 + step, 0.5 + step, 0.5 + step];
        save(&path, 2, 1, &rgb, None, &[]).unwrap();
        let read = seiza_image_io::open(&path).unwrap();
        let samples = &read.samples;
        assert!((samples[0] - 0.5).abs() < step);
        assert!(samples[3] > samples[0]);
    }

    /// A picture is written in each format, a gray one with one channel
    /// where the format has one, and nothing is left beside the file.
    #[test]
    fn a_picture_is_written_in_each_format() {
        use crate::render::Rendered;
        let folder = tempfile::tempdir().unwrap();
        let rendered = |gray: bool| Rendered {
            image: seiza_compose::LinearImage {
                width: 4,
                height: 2,
                channels: 3,
                data: (0..24).map(|at| (at / 3) as f32 / 8.0).collect(),
            },
            peak: 1.0,
            gray,
            not_drawn: Vec::new(),
            awaited: Vec::new(),
            kept: [0, 0, 1, 1],
        };
        for format in ["tif", "png", "fits", "xisf"] {
            for gray in [false, true] {
                let path = folder.path().join(format!("picture-{gray}.{format}"));
                write_file(&rendered(gray), &path, &WriteFile::default()).unwrap();
                let read = seiza_image_io::open(&path).unwrap();
                assert_eq!((read.width, read.height), (4, 2), "{format}");
                let one_channel = gray && format != "png";
                assert_eq!(read.channels, if one_channel { 1 } else { 3 }, "{format}");
                // A file written for an editor comes back upright: the
                // top-left pixel first and the bottom-right last. A PNG
                // is mapped to a display space, so only the others keep
                // the values.
                if format != "png" {
                    let last = *read.samples.last().unwrap();
                    assert_eq!(read.samples[0], 0.0, "{format}");
                    assert!((last - 7.0 / 8.0).abs() < 1e-4, "{format}: {last}");
                }
            }
        }
        // A float TIFF keeps a value above SDR white: a gray, which every
        // color space holds as it is.
        let mut bright = rendered(false);
        bright.image.data[..3].copy_from_slice(&[3.5; 3]);
        bright.peak = 4.0;
        let path = folder.path().join("bright.tif");
        write_file(
            &bright,
            &path,
            &WriteFile {
                tiff_float: true,
                ..Default::default()
            },
        )
        .unwrap();
        let first = seiza_image_io::open(&path).unwrap().samples[0];
        assert!((first - 3.5).abs() < 1e-4, "{first}");
        let left: Vec<String> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('.'))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    /// Every color file says what space it is in, the picture's Color
    /// space: a TIFF, a PNG and a JPEG by its ICC profile, and a FITS and
    /// an XISF by a `COLORSPC` card.
    #[test]
    fn every_color_file_says_what_space_it_is_in() {
        use crate::render::Rendered;
        use psf_studio_core::icc::profile;
        let folder = tempfile::tempdir().unwrap();
        let rendered = Rendered {
            image: seiza_compose::LinearImage {
                width: 4,
                height: 2,
                channels: 3,
                data: (0..24).map(|at| (at % 5) as f32 / 5.0).collect(),
            },
            peak: 1.0,
            gray: false,
            not_drawn: Vec::new(),
            awaited: Vec::new(),
            kept: [0, 0, 1, 1],
        };
        let holds = |path: &Path, text: &[u8]| {
            let bytes = std::fs::read(path).unwrap();
            bytes.windows(text.len()).any(|window| window == text)
        };
        let png_profile = |path: &Path| {
            let decoder =
                png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
            let reader = decoder.read_info().unwrap();
            reader.info().icc_profile.as_ref().map(|icc| icc.to_vec())
        };
        for space in OutputSpace::ALL {
            let how = WriteFile {
                space,
                ..Default::default()
            };
            let icc = profile(space).unwrap();
            let png = folder.path().join(format!("{space}.png"));
            write_file(&rendered, &png, &how).unwrap();
            assert_eq!(png_profile(&png), Some(icc.clone()), "{space}");
            let jpeg = folder.path().join(format!("{space}.jpg"));
            write_file(&rendered, &jpeg, &how).unwrap();
            assert!(holds(&jpeg, &icc), "{space}");
            // So is a TIFF, at 16 bits or as floats.
            for tiff_float in [false, true] {
                let tiff = folder.path().join(format!("{space}-{tiff_float}.tif"));
                write_file(&rendered, &tiff, &WriteFile { tiff_float, ..how }).unwrap();
                assert!(holds(&tiff, &icc), "{space}");
            }
            // A FITS or XISF names the space it is in.
            for format in ["fits", "xisf"] {
                let path = folder.path().join(format!("{space}.{format}"));
                write_file(&rendered, &path, &how).unwrap();
                assert!(holds(&path, b"COLORSPC"), "{format}");
                assert!(holds(&path, space.as_word().as_bytes()), "{space} {format}");
            }
        }
        // An Adobe RGB PNG holds the working space's gray as gray, on its
        // own curve: middle gray's light is the same.
        let gray = for_display(&[0.5, 0.5, 0.5], OutputSpace::AdobeRgb);
        let light = OutputSpace::AdobeRgb.decode(gray[1]);
        assert!(
            (light - seiza_compose::tone::extended_srgb_decode(0.5)).abs() < 1e-4,
            "{gray:?}"
        );
        assert!(gray.iter().all(|channel| (channel - gray[1]).abs() < 1e-4));
    }

    /// The perceptual intent keeps apart two colors a space lacks, which the
    /// relative intent makes one, in a file of the space and in one of the
    /// working space's primaries alike. A color well inside is kept.
    #[test]
    fn a_file_with_the_perceptual_intent_keeps_colors_apart() {
        let space = OutputSpace::Srgb;
        // The same green at two saturations, both outside sRGB.
        let weights = WORKING_SPACE.luma_weights();
        let green = |saturation: f32| {
            let gray = 0.4 * weights[1];
            [0.0, 0.4, 0.0].map(|light: f32| {
                seiza_compose::tone::extended_srgb_encode(gray + saturation * (light - gray))
            })
        };
        let apart = |a: &[f32], b: &[f32]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max)
        };
        let colors: Vec<f32> = [green(1.0), green(0.85), green(0.1)].concat();
        for intent in Intent::ALL {
            let file = in_space(&colors, space, intent);
            let kept = for_display(&within_space(&colors, space, intent), space);
            assert!(apart(&file, &kept) < 2e-3, "{intent}: {file:?}, {kept:?}");
            assert!(
                file.iter().all(|value| (0.0..=1.0).contains(value)),
                "{file:?}"
            );
            let difference = apart(&file[..3], &file[3..6]);
            match intent {
                Intent::Relative => assert!(difference < 2e-3, "{file:?}"),
                Intent::Perceptual => assert!(difference > 0.01, "{file:?}"),
            }
        }
        let [relative, perceptual] = Intent::ALL.map(|intent| in_space(&colors, space, intent));
        assert!(apart(&relative[6..], &perceptual[6..]) < 1e-6);
    }

    /// An AVIF's colors stay in the working space's primaries, brought
    /// inside the picture's Color space: a red that Display P3 lacks comes
    /// back inside it, and a gray, HDR's included, stays as it is.
    #[test]
    fn colors_kept_in_the_working_space_are_brought_inside_a_space() {
        let pixels = within_space(
            &[1.0, 0.0, 0.0, 2.5, 2.5, 2.5],
            OutputSpace::DisplayP3,
            Intent::Relative,
        );
        let red_in_p3 = for_display(&pixels[..3], OutputSpace::DisplayP3);
        let original_in_p3 = for_display(&[1.0, 0.0, 0.0], OutputSpace::DisplayP3);
        for (a, b) in red_in_p3.iter().zip(&original_in_p3) {
            assert!((a - b).abs() < 1e-3, "{red_in_p3:?} and {original_in_p3:?}");
        }
        assert!(pixels[1] > 0.0 && pixels[2] > 0.0, "{pixels:?}");
        for value in &pixels[3..] {
            assert!((value - 2.5).abs() < 1e-3, "{pixels:?}");
        }
    }

    /// A JPEG of a picture that is not HDR is one image. An HDR picture's
    /// has a gain map after its SDR rendition, unless the export leaves
    /// it out, and both hold the same SDR rendition.
    #[test]
    fn a_jpeg_of_an_hdr_picture_has_a_gain_map_unless_left_out() {
        use crate::render::Rendered;
        let folder = tempfile::tempdir().unwrap();
        let rendered = |peak: f32| Rendered {
            image: seiza_compose::LinearImage {
                width: 32,
                height: 16,
                channels: 3,
                data: (0..32 * 16 * 3)
                    .map(|at| {
                        seiza_compose::tone::extended_srgb_encode(
                            peak * ((at / 3) % 32) as f32 / 31.0,
                        )
                    })
                    .collect(),
            },
            peak,
            gray: false,
            not_drawn: Vec::new(),
            awaited: Vec::new(),
            kept: [0, 0, 1, 1],
        };
        // How many JPEG images a file holds: each starts after the end of
        // the one before it.
        let images = |path: &Path| {
            let bytes = std::fs::read(path).unwrap();
            let read = seiza_image_io::open(path).unwrap();
            assert_eq!((read.width, read.height), (32, 16));
            1 + bytes
                .windows(4)
                .filter(|window| *window == [0xFF, 0xD9, 0xFF, 0xD8])
                .count()
        };
        let sdr = folder.path().join("sdr.jpg");
        write_file(&rendered(1.0), &sdr, &WriteFile::default()).unwrap();
        assert_eq!(images(&sdr), 1);
        let hdr = folder.path().join("hdr.jpeg");
        write_file(&rendered(4.0), &hdr, &WriteFile::default()).unwrap();
        assert_eq!(images(&hdr), 2);
        let bytes = std::fs::read(&hdr).unwrap();
        let holds = |text: &[u8]| bytes.windows(text.len()).any(|window| window == text);
        assert!(holds(b"hdrgm:GainMapMax") && holds(b"urn:iso:std:iso:ts:21496:-1"));
        let base_only = folder.path().join("base.jpg");
        write_file(
            &rendered(4.0),
            &base_only,
            &WriteFile {
                jpeg_sdr_only: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(images(&base_only), 1);
        // The SDR rendition is the same with and without the gain map: it
        // rises across the picture and ends near white.
        let row = |path: &Path| -> Vec<u8> {
            let read = seiza_image_io::open(path).unwrap();
            (0..32)
                .map(|x| (read.samples[(8 * 32 + x) * read.channels] * 255.0).round() as u8)
                .collect()
        };
        let (with_map, alone) = (row(&hdr), row(&base_only));
        assert!(with_map
            .iter()
            .zip(&alone)
            .all(|(a, b)| a.abs_diff(*b) <= 2));
        assert!(alone
            .windows(2)
            .all(|pair| pair[1].saturating_add(2) >= pair[0]));
        assert!(alone[31] > 245, "{}", alone[31]);
        // A name with either spelling of the extension keeps it.
        assert_eq!(
            with_format(PathBuf::from("/p/M31.jpeg"), "jpg"),
            PathBuf::from("/p/M31.jpeg")
        );
        assert_eq!(
            with_format(PathBuf::from("/p/M31"), "jpg"),
            PathBuf::from("/p/M31.jpg")
        );
    }

    #[cfg(feature = "avif")]
    #[test]
    fn an_hdr_avif_is_written() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("picture.avif");
        let rgb: Vec<f32> = (0..16 * 16 * 3).map(|at| (at % 7) as f32 / 4.0).collect();
        save_hdr_avif(&path, 16, 16, &rgb).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 0);
    }

    #[test]
    fn layers_that_add_to_white_still_do_in_the_working_space() {
        let primaries = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut sum = [0.0_f32; 3];
        for color in primaries {
            let working = crate::canvas::working_color(color);
            for channel in 0..3 {
                sum[channel] += working[channel];
            }
        }
        assert!(
            sum.iter().all(|channel| (channel - 1.0).abs() < 2e-3),
            "{sum:?}"
        );
        // White in the working space is white on a Display P3 file.
        let white = for_display(&[0.5, 0.5, 0.5], OutputSpace::DisplayP3);
        assert!(
            white.iter().all(|channel| (channel - 0.5).abs() < 1e-3),
            "{white:?}"
        );
        // Rec. 2020's green, which Display P3 cannot show, keeps its hue.
        let green = for_display(&[0.0, 1.0, 0.0], OutputSpace::DisplayP3);
        assert!(green.iter().all(|channel| *channel >= 0.0), "{green:?}");
        assert!(green[1] > green[0] && green[1] > green[2], "{green:?}");
    }
}
