//! The white of each HDR layered stretch, measured from the store at full
//! resolution and kept for every scene that reads the same store.
use super::{maps_key, BandRead, LayeredMaps, Region, RegionReader, ResolvedLayered, StoreTiles};
use rayon::prelude::*;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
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

/// What a scan measures: the bands read, their stretch range, the layered
/// stretch and its maps.
pub(super) struct Asked<'a> {
    pub reads: &'a [BandRead],
    pub range: (f32, f32),
    pub layered: &'a ResolvedLayered,
    pub maps: &'a Arc<LayeredMaps>,
}

/// The whites measured from one store, by what each was measured with. A
/// failed measure is kept too: the store's file is read the same way each
/// time, so it is not read again for the same white.
#[derive(Default)]
pub(super) struct Cache {
    known: Mutex<VecDeque<(Key, Entry)>>,
    /// Whether a scan started by [`Cache::measure_soon`] is under way. One
    /// runs at a time: a setting dragged through many values asks for many
    /// whites, and only the one asked for when a scan ends is of use.
    scanning: AtomicBool,
    /// How many of those scans have ended.
    ended: AtomicU64,
}

impl Cache {
    fn entry(&self, asked: &Asked) -> Result<Entry, String> {
        let [median, noise, hdr, amount, threshold, scale, _] = maps_key(asked.layered);
        let key = Key {
            planes: asked.reads.iter().map(|r| (r.plane, r.corrected)).collect(),
            range: asked.range,
            compression: [median, noise, hdr, amount, threshold, scale],
        };
        let mut known = self
            .known
            .lock()
            .map_err(|_| "the measured highlights are unavailable".to_string())?;
        if let Some((_, hit)) = known.iter().find(|(other, _)| *other == key) {
            return Ok(hit.clone());
        }
        if known.len() >= 64 {
            known.pop_front();
        }
        let entry = Entry::default();
        known.push_back((key, entry.clone()));
        Ok(entry)
    }

    /// The white `asked` describes, measured now if it has not been. Two
    /// callers that ask for one white at once share one scan.
    pub(super) fn measure(&self, store: &StoreTiles, asked: &Asked) -> Result<f32, String> {
        let entry = self.entry(asked)?;
        entry.get_or_init(|| scan(store, asked)).clone()
    }

    /// The white `asked` describes when it has been measured. Otherwise
    /// `None`, and a scan for it starts on a thread of its own unless one
    /// is under way; [`Cache::ended`] counts the scans that have ended, so
    /// a caller can ask again then.
    pub(super) fn measure_soon(
        &self,
        store: &Arc<StoreTiles>,
        asked: &Asked,
    ) -> Option<Result<f32, String>> {
        let entry = match self.entry(asked) {
            Ok(entry) => entry,
            Err(error) => return Some(Err(error)),
        };
        if let Some(known) = entry.get() {
            return Some(known.clone());
        }
        if self.scanning.swap(true, Ordering::AcqRel) {
            return None;
        }
        let store = store.clone();
        let reads = asked.reads.to_vec();
        let range = asked.range;
        let layered = *asked.layered;
        let maps = asked.maps.clone();
        let started = std::thread::Builder::new()
            .name("measure highlights".into())
            .spawn(move || {
                let asked = Asked {
                    reads: &reads,
                    range,
                    layered: &layered,
                    maps: &maps,
                };
                entry.get_or_init(|| scan(&store, &asked));
                store.highlights.scanning.store(false, Ordering::Release);
                store.highlights.ended.fetch_add(1, Ordering::AcqRel);
            });
        if started.is_err() {
            self.scanning.store(false, Ordering::Release);
        }
        None
    }

    /// Whether a scan started by [`Cache::measure_soon`] is under way.
    pub(super) fn scanning(&self) -> bool {
        self.scanning.load(Ordering::Acquire)
    }

    /// How many scans started by [`Cache::measure_soon`] have ended.
    pub(super) fn ended(&self) -> u64 {
        self.ended.load(Ordering::Acquire)
    }
}

// Seiza's full-resolution white (`ResolvedLayered::highlight_rows`), in
// strips so even a large mosaic doesn't need another full image in memory.
// Each strip is read with one more row on each side that the image has, so
// Seiza can check the eight neighbors of a sample on the strip's edge: a
// single hot pixel on plain sky does not set the white.
fn scan(store: &StoreTiles, asked: &Asked) -> Result<f32, String> {
    let Asked {
        reads,
        range: (black, white),
        layered,
        maps,
    } = *asked;
    let level = store
        .full_level()
        .ok_or("the store has no full-resolution image")?;
    let shape = level.shape();
    let (planes, reads) = crate::derived::planes_read(reads);
    let span = (white - black).max(f32::MIN_POSITIVE);
    let mut measured = seiza_stretch::LayeredHighlights::default();
    for top in (0..shape.height).step_by(STRIP_ROWS) {
        let rows = (shape.height - top).min(STRIP_ROWS);
        let first = top.saturating_sub(1);
        let end = (top + rows + 1).min(shape.height);
        let data = level
            .read_planes(Region::new(0, first, shape.width, end - first), &planes)
            .map_err(|error| error.to_string())?;
        let luminance: Vec<f32> = data
            .par_chunks_exact(planes.len())
            .map(|pixel| {
                let unit = |read: &BandRead| {
                    let mut value = pixel[read.plane];
                    if let Some((plane, mix)) = read.corrected {
                        value += (pixel[plane] - value) * mix;
                    }
                    (value - black) / span
                };
                match reads.as_slice() {
                    [one] => unit(one),
                    [r, g, b] => seiza_stretch::rgb_luminance(unit(r), unit(g), unit(b)),
                    _ => unreachable!("one band or linked RGB"),
                }
            })
            .collect();
        let strip = (top - first)..(top - first + rows);
        measured =
            measured.merge(layered.highlight_rows(&luminance, shape.width, first, strip, maps));
    }
    Ok(measured.white(maps))
}

// The rows of the store one read measures.
const STRIP_ROWS: usize = 256;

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
        assert_eq!(store.highlights.known.lock().unwrap().len(), 1);
        let StretchModel::LayeredHdr(params) = &mut model else {
            unreachable!()
        };
        params.hdr.core_compression = 0.0;
        draw(2, &model, 2.0);
        assert_eq!(store.highlights.known.lock().unwrap().len(), 2);
        let other = super::StoreTiles::open(&path).unwrap();
        assert!(other.highlights.known.lock().unwrap().is_empty());
    }
    /// A canvas does not wait for the white: the stretch is drawn with its
    /// maps' white while one scan measures the store, and with the
    /// measured white once the scan has ended.
    #[test]
    fn a_store_that_measures_soon_draws_meanwhile_and_counts_the_measure() {
        let (width, height) = (256, 256);
        let pixel = |_: usize, x: usize, y: usize| match (x, y) {
            (40, 40) => 99.0,
            // A star's wing: a bright pixel alone on the sky is a hot pixel.
            (41, 40) => 0.5,
            _ => 0.05 + (((x + y * width) * 7919) % 101) as f32 * 1e-4,
        };
        let folder = tempfile::tempdir().unwrap();
        let path = crate::render_tests::write_store(folder.path(), width, height, &["ha"], &pixel);
        let (store, mut bands) = open_store(&path).unwrap();
        let store = Arc::new(store);
        store.measure_highlights_soon();
        bands.store = Some(store.clone());
        let model: StretchModel =
            serde_json::from_value(serde_json::json!({"type":"layered-hdr"})).unwrap();
        let stretches = bands.stretches(&[]).unwrap();
        let white = || {
            stretches[0]
                .transfer(
                    std::slice::from_ref(&model),
                    0.0,
                    (2.0, 0.75),
                    &|_| None,
                    &mut Vec::new(),
                )
                .stages
                .iter()
                .find_map(|stage| match stage {
                    TransferStage::Layered(stage) => Some(stage.maps.white),
                    _ => None,
                })
                .unwrap()
        };
        let meanwhile = white();
        let waited = std::time::Instant::now();
        while store.highlights_measured() == 0 {
            assert!(waited.elapsed().as_secs() < 30, "the measure did not end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!store.measuring_highlights());
        // The star's core is averaged away at a quarter of the resolution,
        // and found at full resolution.
        let measured = white();
        assert!(measured > 2.0 * meanwhile, "{measured} {meanwhile}");
        assert_eq!(white(), measured);
        assert_eq!(store.highlights_measured(), 1);
    }

    /// A hot pixel, far above a sky that all eight of its neighbors are
    /// at, does not set the white, on the edge of a strip or inside one. A
    /// star, whose wing is above the sky, does.
    #[test]
    fn a_hot_pixel_on_plain_sky_does_not_set_the_white() {
        let (width, height) = (128, 2 * STRIP_ROWS);
        let sky = |x: usize, y: usize| 0.05 + (((x + y * width) * 7919) % 101) as f32 * 1e-4;
        let measured = |hot: &[(usize, usize)], star: Option<f32>| {
            let pixel = |_: usize, x: usize, y: usize| match (x, y) {
                (40, 40) => star.unwrap_or_else(|| sky(x, y)),
                (41, 40) if star.is_some() => 0.5,
                at if hot.contains(&at) => 500.0,
                _ => sky(x, y),
            };
            let folder = tempfile::tempdir().unwrap();
            let path =
                crate::render_tests::write_store(folder.path(), width, height, &["ha"], &pixel);
            let (store, mut bands) = open_store(&path).unwrap();
            bands.store = Some(Arc::new(store));
            let model: StretchModel =
                serde_json::from_value(serde_json::json!({"type":"layered-hdr"})).unwrap();
            let stretches = bands.stretches(&[]).unwrap();
            stretches[0]
                .transfer(
                    std::slice::from_ref(&model),
                    0.0,
                    (2.0, 0.75),
                    &|_| None,
                    &mut Vec::new(),
                )
                .stages
                .iter()
                .find_map(|stage| match stage {
                    TransferStage::Layered(stage) => Some(stage.maps.white),
                    _ => None,
                })
                .unwrap()
        };
        // The last row of the first strip, the first of the second, and
        // one inside a strip.
        let hot = [(100, STRIP_ROWS - 1), (20, STRIP_ROWS), (64, 300)];
        let star = measured(&[], Some(99.0));
        let both = measured(&hot, Some(99.0));
        assert!((both - star).abs() <= star * 0.02, "{both} {star}");
        let alone = measured(&hot, None);
        assert!(alone < 0.5 * star, "{alone} {star}");
    }

    /// A store that cannot be read gives the stretch its maps' white and
    /// the reason, and is not read again for the same white.
    #[test]
    fn a_failed_measure_is_kept_and_reported() {
        let (width, height) = (64, 64);
        let pixel = |_: usize, x: usize, y: usize| 0.05 + ((x + y * width) % 101) as f32 * 1e-4;
        let folder = tempfile::tempdir().unwrap();
        let path = crate::render_tests::write_store(folder.path(), width, height, &["ha"], &pixel);
        let (store, mut bands) = open_store(&path).unwrap();
        let store = Arc::new(store);
        bands.store = Some(store.clone());
        let model: StretchModel =
            serde_json::from_value(serde_json::json!({"type":"layered-hdr"})).unwrap();
        let mut stretches = bands.stretches(&[]).unwrap();
        // The band is read from a channel the store does not have.
        let (_, read) = stretches[0].source.as_mut().unwrap();
        read.plane = 40;
        let draw = || {
            stretches[0].transfer(
                std::slice::from_ref(&model),
                0.0,
                (2.0, 0.75),
                &|_| None,
                &mut Vec::new(),
            )
        };
        assert!(stretches[0].highlights_failure().is_none());
        let drawn = draw();
        assert!(drawn
            .stages
            .iter()
            .any(|stage| matches!(stage, TransferStage::Layered(_))));
        assert!(stretches[0].highlights_failure().is_some());
        draw();
        let known = store.highlights.known.lock().unwrap();
        assert_eq!(known.len(), 1);
        assert!(known[0].1.get().is_some_and(|result| result.is_err()));
    }
}
