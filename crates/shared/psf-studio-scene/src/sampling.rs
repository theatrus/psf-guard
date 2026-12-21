//! Samples a scene's stretches are resolved from, worked out on the CPU:
//! the picture at the patches the canvas samples, and the narrowband
//! balance of H-alpha, OIII and SII.
//!
//! PSF Studio runs these on threads of its own and keeps their results by
//! id (`scene_worker.rs` in the app).

use std::sync::Arc;

/// `picture` at `patches`, rendered on the CPU from the store: red, green
/// and blue interleaved, patch after patch, as the canvas samples them.
/// `None` when the store cannot be read.
pub fn sample_patches(
    picture: &seiza_compose::picture::Picture,
    store: &std::path::Path,
    planes: Vec<Arc<crate::derived::DerivedPlane>>,
    patches: &[[u32; 2]],
    size: u32,
) -> Option<Vec<f32>> {
    use seiza_compose::render::{render_image, RenderOptions};
    let (tiles, _) = crate::store_tiles::open_store(store).ok()?;
    let source = crate::store_tiles::StoreSource::new(tiles).with_planes(planes);
    let size = size as usize;
    let mut samples = Vec::with_capacity(patches.len() * size * size * 3);
    for origin in patches {
        let region = seiza_compose::ReferenceRegion {
            x: origin[0] as usize,
            y: origin[1] as usize,
            width: size,
            height: size,
        };
        let image = render_image(picture, &source, region, &RenderOptions::default()).ok()?;
        if image.channels == 3 {
            samples.extend_from_slice(&image.data);
        } else {
            samples.extend(image.data.iter().flat_map(|value| [*value; 3]));
        }
    }
    Some(samples)
}

/// The id of a narrowband balance resolved from `source` with the bands'
/// samples of `bands_generation`.
pub fn balance_id(source: u64, bands_generation: u64) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&(source, bands_generation), &mut hasher);
    std::hash::Hasher::finish(&hasher)
}

/// The narrowband balance of H-alpha, OIII and maybe SII, each at a quarter
/// of the resolution through its stretch: for each band, the background
/// and midtone of its curve, or NaN for a band left as it is.
pub fn balance_quarter(
    reads: &[(Vec<f32>, seiza_compose::picture::Transfer)],
    width: usize,
    height: usize,
    options: &seiza_compose::NarrowbandBalanceOptions,
) -> Option<Vec<f32>> {
    let pixels = width * height;
    let mut data = vec![0.0_f32; pixels * 3];
    for (channel, (quarter, transfer)) in reads.iter().enumerate().take(3) {
        for (at, value) in quarter.iter().enumerate().take(pixels) {
            // Each sample where it is at full resolution, for a layered
            // stretch's maps.
            let (x, y) = ((at % width) as i64 * 4 + 2, (at / width) as i64 * 4 + 2);
            let mut sample = [*value];
            transfer.apply_guided(&mut sample, [x, y], 1, &|_| None);
            data[at * 3 + channel] = if sample[0].is_finite() {
                sample[0].clamp(0.0, 1.0)
            } else {
                f32::NAN
            };
        }
    }
    let mut image = seiza_compose::LinearImage::new(width, height, 3, data).ok()?;
    let report = seiza_compose::balance_narrowband(&mut image, options).ok()?;
    Some(
        report
            .channels
            .iter()
            .flat_map(|channel| match (channel.background, channel.midtone) {
                (Some(background), Some(midtone)) => [background as f32, midtone as f32],
                _ => [f32::NAN; 2],
            })
            .collect(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;

    /// H-alpha bright, OIII faint: OIII gets a curve, through each band's
    /// transfer, and H-alpha, the reference, none.
    #[test]
    fn the_balance_is_resolved_from_the_stretched_quarters() {
        let (width, height) = (120, 90);
        let plane = |level: f32, gain: f32| -> Vec<f32> {
            (0..width * height)
                .map(|at| {
                    let (x, y) = ((at % width) as f32, (at / width) as f32);
                    let wave = ((x * 0.09).sin() * (y * 0.07).cos()).max(0.0);
                    level + gain * wave + ((at * 7919) % 97) as f32 / 97.0 * 0.01
                })
                .collect()
        };
        let identity = seiza_compose::picture::Transfer::identity();
        let reads = vec![
            (plane(0.15, 0.6), identity.clone()),
            (plane(0.1, 0.15), identity.clone()),
        ];
        let options = seiza_compose::NarrowbandBalanceOptions {
            has_sii: false,
            ..Default::default()
        };
        let curves = balance_quarter(&reads, width, height, &options).unwrap();
        assert!(curves[0].is_nan() && curves[1].is_nan(), "{curves:?}");
        assert!(
            curves[2].is_finite() && curves[3] > 0.0 && curves[3] < 0.5,
            "{curves:?}"
        );
    }
}
