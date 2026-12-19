//! Preview artifacts shared by the server's preview queue and stack
//! previews: their readiness as the frontend polls it, the size buckets,
//! atomic temporary paths and the annotated star preview.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

/// Readiness of a cache artifact, as reported to the polling frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum GenerationState {
    Ready,
    Generating,
    Error,
}

/// Status payload for one artifact (batch-status response element).
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct GenerationStatus {
    pub state: GenerationState,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

/// The statuses a batch request asked for, parallel to its requests.
#[derive(Debug, Serialize)]
pub struct GenerationStatusBatch {
    pub statuses: Vec<GenerationStatus>,
}

impl GenerationStatus {
    pub fn ready() -> Self {
        Self {
            state: GenerationState::Ready,
            error: None,
        }
    }
    pub fn generating() -> Self {
        Self {
            state: GenerationState::Generating,
            error: None,
        }
    }
    pub fn error(msg: String) -> Self {
        Self {
            state: GenerationState::Error,
            error: Some(msg),
        }
    }
}

/// Unique sibling temp path for atomic-rename generation.
/// A calibration master's preview to draw: the master's file, where its
/// PNG goes and the display stretch.
#[derive(Debug, Clone)]
pub struct MasterPreview {
    pub fits_path: PathBuf,
    pub cache_path: PathBuf,
    pub midtone: f64,
    pub shadow: f64,
    pub max_dimensions: Option<(u32, u32)>,
}

pub fn temp_path(cache_path: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut s = cache_path.as_os_str().to_os_string();
    s.push(format!(
        ".tmp.{}.{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    PathBuf::from(s)
}

/// Build the annotated (star-marked) PNG for a frame and write it to `out_path`.
/// Extracted from the former inline handler body so the queue worker and the
/// pre-generation task share one implementation.
pub fn generate_annotated(
    fits_path: &Path,
    out_path: &Path,
    size: &str,
    max_stars: usize,
    encoding: crate::preview_format::PreviewEncoding,
) -> anyhow::Result<()> {
    use crate::commands::annotate_stars_common::create_annotated_image;
    use image::{ColorType, Rgb};
    use psf_guard_quality::image_analysis::FitsImage;

    let fits = FitsImage::from_file(fits_path)?;
    // Telescope-class preset from the frame's own headers, so a wide-field
    // or long-focal-length frame is annotated with knobs sized to its stars.
    let (params, _class) = psf_guard_quality::star_detection::params_for_frame_path(fits_path);
    let label_scale = hfr_label_scale_for(fits.width as u32, size);
    let rgb = create_annotated_image(
        &fits,
        &params,
        max_stars,
        0.2,
        -2.8,
        Rgb([255, 255, 0]),
        Some(label_scale),
    )?;
    let final_image = resize_rgb_for_size(rgb, fits.width, fits.height, size);

    let (w, h) = final_image.dimensions();
    // The markers are line art, where JPEG rings hardest. An operator who
    // chose JPEG for the cache gets it here too rather than a surprising
    // exception, but that is the place to look first if a marker seems to
    // have a halo.
    encoding.write(out_path, &final_image, w, h, ColorType::Rgb8)
}

/// Resize an RGB image to the requested size bucket (matches the preview
/// dimension buckets): `large` → 2000px, `original` → none, else → 1200px.
fn resize_rgb_for_size(
    img: image::RgbImage,
    width: usize,
    height: usize,
    size: &str,
) -> image::RgbImage {
    let cap: Option<u32> = match size {
        "original" => None,
        "large" => Some(2000),
        _ => Some(1200),
    };
    let Some(cap) = cap else { return img };
    if width as u32 <= cap && height as u32 <= cap {
        return img;
    }
    let aspect = width as f32 / height as f32;
    let (nw, nh) = if width > height {
        (cap, (cap as f32 / aspect) as u32)
    } else {
        ((cap as f32 * aspect) as u32, cap)
    };
    image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Lanczos3)
}

/// Pixel dimension bucket for a preview `size` (shared by the preview handler
/// and the queue): `large` → 2000², `original` → none, else → 1200².
pub fn max_dimensions_for_size(size: &str) -> Option<(u32, u32)> {
    match size {
        "large" => Some((2000, 2000)),
        "original" => None,
        _ => Some((1200, 1200)),
    }
}

/// Bitmap-font scale for HFR labels drawn at native resolution, chosen so a
/// label still reads ~11 px tall after the image is downscaled to `size`
/// (glyphs are 7 px tall at scale 1). "original" is never downscaled, so a
/// small fixed scale keeps labels crisp without dwarfing the stars.
fn hfr_label_scale_for(native_width: u32, size: &str) -> u32 {
    match max_dimensions_for_size(size) {
        None => 2,
        Some((target_width, _)) => {
            let downscale = f64::from(native_width.max(1)) / f64::from(target_width);
            ((downscale * 11.0 / 7.0).round() as u32).clamp(2, 16)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_path_is_unique_sibling() {
        let cache = PathBuf::from("/cache/previews/abc.png");
        let a = temp_path(&cache);
        let b = temp_path(&cache);
        assert_ne!(a, b, "temp paths must be unique per call");
        assert_eq!(a.parent(), cache.parent(), "temp file stays in cache dir");
        assert!(a.to_string_lossy().contains("abc.png.tmp."));
    }

    #[test]
    fn max_dimensions_buckets() {
        assert_eq!(max_dimensions_for_size("large"), Some((2000, 2000)));
        assert_eq!(max_dimensions_for_size("screen"), Some((1200, 1200)));
        assert_eq!(max_dimensions_for_size("original"), None);
        assert_eq!(max_dimensions_for_size("weird"), Some((1200, 1200)));
    }

    #[test]
    fn hfr_label_scale_tracks_the_downscale() {
        // 26MP-class frame at screen size: 6248/1200 ≈ 5.2× downscale, so
        // labels need scale 8 (56 px native → ~11 px on screen).
        assert_eq!(hfr_label_scale_for(6248, "screen"), 8);
        assert_eq!(hfr_label_scale_for(6248, "large"), 5);
        // No downscale: a small fixed scale.
        assert_eq!(hfr_label_scale_for(6248, "original"), 2);
        // A frame already at target size never drops below readable.
        assert_eq!(hfr_label_scale_for(1200, "screen"), 2);
        // 61MP-class frame stays within the clamp.
        assert_eq!(hfr_label_scale_for(9576, "screen"), 13);
    }
}
