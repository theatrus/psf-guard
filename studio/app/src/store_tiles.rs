//! The synthetic document written out as a store to try the canvas with,
//! and what the canvas draws from when it has no store.
//!
//! A tile store as the canvas's source of tiles, and its bands, are in
//! `psf-studio-scene` (`store_tiles`), which PSF Guard's server also builds.

use crate::image_steps::{Domain, ImageShape, Region};
use crate::studio_model::{
    MemoryBudget, RegionReader, SampleFormat, StoreOptions, StudioError, TileStore,
};
use psf_studio_render::synth::{generate_tile, TileKey, BANDS, DOC_HEIGHT, DOC_WIDTH, TILE};
use psf_studio_render::{Pyramid, TileSource};
pub use psf_studio_scene::store_tiles::*;
use std::path::Path;
use std::sync::Arc;

/// Part of the synthetic document, read by region, so it can be written to
/// a store.
struct SyntheticRegion {
    shape: ImageShape,
    /// The synthetic tile at this region's top left corner.
    origin: (u16, u16),
}

impl RegionReader for SyntheticRegion {
    fn shape(&self) -> ImageShape {
        self.shape
    }

    fn domain(&self) -> Domain {
        Domain::Linear
    }

    fn peak_bytes(&self, region: Region) -> u64 {
        // The result, and one synthetic tile.
        ((region.width * region.height + (TILE * TILE) as usize) * BANDS * 4) as u64
    }

    fn read(&self, region: Region) -> Result<Vec<f32>, StudioError> {
        region.check(self.shape)?;
        let tile = TILE as usize;
        let plane = tile * tile;
        let mut out = vec![0f32; region.width * region.height * BANDS];
        for ty in region.y / tile..=(region.bottom() - 1) / tile {
            for tx in region.x / tile..=(region.right() - 1) / tile {
                let samples = generate_tile(TileKey {
                    level: 0,
                    x: self.origin.0 + tx as u16,
                    y: self.origin.1 + ty as u16,
                });
                let rows = region.y.max(ty * tile)..region.bottom().min((ty + 1) * tile);
                let columns = region.x.max(tx * tile)..region.right().min((tx + 1) * tile);
                for y in rows {
                    for x in columns.clone() {
                        let from = (y - ty * tile) * tile + (x - tx * tile);
                        let to = ((y - region.y) * region.width + (x - region.x)) * BANDS;
                        for band in 0..BANDS {
                            out[to + band] =
                                half::f16::from_bits(samples[band * plane + from]).to_f32();
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Writes a `width` by `height` part of the synthetic document to a store.
pub fn write_synthetic_store(path: &Path, width: usize, height: usize) -> Result<(), StudioError> {
    let width = width.min(DOC_WIDTH as usize / 2);
    let height = height.min(DOC_HEIGHT as usize / 2);
    let source = SyntheticRegion {
        shape: ImageShape::new(width, height, BANDS),
        origin: (8, 6),
    };
    let options = StoreOptions {
        tile: TILE as usize,
        sample: SampleFormat::F32,
        budget: MemoryBudget::new(256 << 20),
        key: "synthetic".to_string(),
        channels: Vec::new(),
    };
    TileStore::create(path, &source, &options).map(|_| ())
}

/// Each band of the synthetic document, analysed from a few of its tiles.
fn analyse_synthetic() -> Bands {
    let plane = (TILE * TILE) as usize;
    let mut bands = vec![Vec::new(); BANDS];
    for (x, y) in [(5, 4), (20, 12), (33, 9), (45, 30), (12, 28), (50, 18)] {
        let samples = generate_tile(TileKey { level: 0, x, y });
        for (band, values) in bands.iter_mut().enumerate() {
            values.extend(
                samples[band * plane..(band + 1) * plane]
                    .iter()
                    .map(|bits| half::f16::from_bits(*bits).to_f32()),
            );
        }
    }
    Bands::of_samples(bands)
}

/// The tile source the options ask for, with its bands.
/// A picture of one black pixel: what the canvas draws while the store it
/// is to show opens on a thread of its own.
pub struct Blank;

impl TileSource for Blank {
    fn pyramid(&self) -> Pyramid {
        Pyramid {
            width: 1,
            height: 1,
            levels: 1,
        }
    }

    fn bands(&self) -> usize {
        1
    }

    fn tile(&self, _: TileKey) -> Vec<u16> {
        vec![0; (TILE * TILE) as usize]
    }
}

/// The canvas's source of tiles for the store at `open`, or a synthetic
/// one. `gaia` is where a star layer's Catalog color reads the Gaia
/// photometry catalog: the place color calibration reads it.
pub fn source(
    open: Option<&Path>,
    gaia: psf_studio_core::calibration::GaiaSource,
) -> Result<(Arc<dyn TileSource>, Bands), String> {
    match open {
        Some(path) => {
            let (mut store, mut bands) = open_store(path)?;
            store.read_gaia_from(gaia);
            let store = Arc::new(store);
            // A canvas does not wait for a layered stretch's white to be
            // measured from the whole store: `Studio::follow_derived`
            // resolves the stretches again when it is.
            store.measure_highlights_soon();
            bands.store = Some(store.clone());
            Ok((store, bands))
        }
        None => Ok((
            Arc::new(psf_studio_render::synth::Synthetic),
            analyse_synthetic(),
        )),
    }
}
