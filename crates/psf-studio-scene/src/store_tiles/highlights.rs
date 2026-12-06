//! Full-resolution HDR whites, shared by scenes reading the same immutable store.
use super::{maps_key, BandRead, LayeredMaps, Region, RegionReader, ResolvedLayered, StoreTiles};
use rayon::prelude::*;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock},
};

type Plane = (usize, Option<(usize, f32)>);

#[derive(PartialEq)]
struct Key {
    planes: Vec<Plane>,
    range: (f32, f32),
    compression: [u64; 6],
}

type Entry = Arc<OnceLock<Result<f32, String>>>;

#[derive(Default)]
pub(super) struct Cache(Mutex<VecDeque<(Key, Entry)>>);

impl Cache {
    pub(super) fn measure(
        &self,
        store: &StoreTiles,
        reads: &[BandRead],
        range: (f32, f32),
        layered: &ResolvedLayered,
        maps: &LayeredMaps,
    ) -> Result<f32, String> {
        let [median, noise, hdr, amount, threshold, scale, _] = maps_key(layered);
        let key = Key {
            planes: reads.iter().map(|r| (r.plane, r.corrected)).collect(),
            range,
            compression: [median, noise, hdr, amount, threshold, scale],
        };
        // Coalesce concurrent requests without holding the cache across I/O.
        let entry = {
            let mut cache = self
                .0
                .lock()
                .map_err(|_| "HDR measurement cache unavailable")?;
            if let Some((_, hit)) = cache.iter().find(|(other, _)| *other == key) {
                hit.clone()
            } else {
                if cache.len() >= 64 {
                    cache.pop_front();
                }
                let entry = Entry::default();
                cache.push_back((key, entry.clone()));
                entry
            }
        };
        let result = entry
            .get_or_init(|| scan(store, reads, range, layered, maps))
            .clone();
        if result.is_err()
            && let Ok(mut cache) = self.0.lock()
        {
            cache.retain(|(_, other)| !Arc::ptr_eq(other, &entry));
        }
        result
    }
}

// The same reduction as Seiza's ResolvedLayered::brightest, in strips so
// even a large mosaic doesn't need another full image in memory.
fn scan(
    store: &StoreTiles,
    reads: &[BandRead],
    (black, white): (f32, f32),
    layered: &ResolvedLayered,
    maps: &LayeredMaps,
) -> Result<f32, String> {
    let level = store.full_level().ok_or("No full-resolution image")?;
    let shape = level.shape();
    let (planes, reads) = crate::derived::planes_read(reads);
    let span = (white - black).max(f32::MIN_POSITIVE);
    let mut brightest = 0.0_f32;
    for top in (0..shape.height).step_by(256) {
        let rows = (shape.height - top).min(256);
        let data = level
            .read_planes(Region::new(0, top, shape.width, rows), &planes)
            .map_err(|error| format!("Could not measure HDR highlights. {error}"))?;
        let peak = data
            .par_chunks_exact(shape.width * planes.len())
            .enumerate()
            .map(|(dy, row)| {
                row.chunks_exact(planes.len())
                    .enumerate()
                    .map(|(x, pixel)| {
                        let unit = |read: &BandRead| {
                            let mut value = pixel[read.plane];
                            if let Some((plane, mix)) = read.corrected {
                                value += (pixel[plane] - value) * mix;
                            }
                            (value - black) / span
                        };
                        let value = match reads.as_slice() {
                            [one] => unit(one),
                            [r, g, b] => seiza_stretch::rgb_luminance(unit(r), unit(g), unit(b)),
                            _ => unreachable!("one band or linked RGB"),
                        };
                        layered.compress(value, maps.sample(x, top + dy).core)
                    })
                    .filter(|v| v.is_finite())
                    .fold(0.0_f32, f32::max)
            })
            .reduce(|| 0.0_f32, f32::max);
        brightest = brightest.max(peak);
    }
    Ok(brightest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store_tiles::{open_store, StretchModel, TransferStage};

    #[test]
    fn a_bright_cloud_and_isolated_peaks_use_the_local_gain_and_cache_by_source() {
        let (width, height) = (256, 512);
        let pixel = |_: usize, x: usize, y: usize| match (x, y) {
            (40, 40) => 99.0,
            (200, 456) => 100.0,
            (88..168, 88..168) => 10.0,
            _ => 0.05 + (((x + y * width) * 7919) % 101) as f32 * 1e-4,
        };
        let folder = tempfile::tempdir().unwrap();
        let path = crate::render_tests::write_store(
            folder.path(),
            width,
            height,
            &["red", "green", "blue"],
            &pixel,
        );
        let (store, mut bands) = open_store(&path).unwrap();
        let store = Arc::new(store);
        bands.store = Some(store.clone());
        bands.linked = vec![vec![0, 1, 2]];
        let mut model: StretchModel =
            serde_json::from_value(serde_json::json!({"type":"layered-hdr"})).unwrap();
        let draw = |index: usize, model: &StretchModel, headroom| {
            let stretches = bands.stretches(&[]).unwrap();
            let band = &stretches[index];
            let transfer = band.transfer(
                std::slice::from_ref(model),
                0.0,
                (headroom, 0.75),
                &|_| Some(3),
                &mut Vec::new(),
            );
            let stage = transfer
                .stages
                .iter()
                .find_map(|s| match s {
                    TransferStage::Layered(stage) => Some(stage),
                    _ => None,
                })
                .unwrap();
            let data: Vec<_> = (0..width * height)
                .map(|i| pixel(0, i % width, i / width))
                .collect();
            let unit = band.domain.apply(&data, 1).unwrap();
            let luma: Vec<_> = unit
                .iter()
                .map(|&v| seiza_stretch::rgb_luminance(v, v, v))
                .collect();
            let exact = stage.layered.brightest(&luma, width, &stage.maps);
            assert!(
                (stage.maps.white - exact).abs() <= exact * 1e-5,
                "{} vs {exact}",
                stage.maps.white
            );
            stage.maps.white
        };
        let first = draw(0, &model, 2.0);
        assert_eq!(first, draw(1, &model, 1.0));
        assert_eq!(store.highlights.0.lock().unwrap().len(), 1);
        let StretchModel::LayeredHdr(params) = &mut model else {
            unreachable!()
        };
        params.hdr.core_compression = 0.0;
        draw(2, &model, 2.0);
        assert_eq!(store.highlights.0.lock().unwrap().len(), 2);
        let other = super::StoreTiles::open(&path).unwrap();
        assert!(other.highlights.0.lock().unwrap().is_empty());
    }
}
