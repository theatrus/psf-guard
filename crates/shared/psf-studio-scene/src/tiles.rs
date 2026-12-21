//! Where the canvas gets its tiles.

/// The side of a tile, in pixels.
pub const TILE: u32 = 512;

/// One tile of the pyramid. Level 0 is full resolution; each level halves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    pub level: u8,
    pub x: u16,
    pub y: u16,
}

/// The size of a document and the number of levels in its pyramid. Level 0
/// is full resolution, and each further level halves the one before it,
/// rounding up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pyramid {
    pub width: u32,
    pub height: u32,
    /// The number of levels, counting level 0.
    pub levels: u8,
}

impl Pyramid {
    /// A pyramid whose last level fits in one tile.
    pub fn for_size(width: u32, height: u32) -> Self {
        let mut levels = 1u8;
        while (width.max(height) - 1) >> (levels - 1) >= TILE {
            levels += 1;
        }
        Self {
            width,
            height,
            levels,
        }
    }

    /// The coarsest level.
    pub fn max_level(&self) -> u8 {
        self.levels.saturating_sub(1)
    }

    /// How many tiles a level has across and down.
    pub fn tiles_across(&self, level: u8) -> (u32, u32) {
        let span = TILE << level;
        (self.width.div_ceil(span), self.height.div_ceil(span))
    }

    /// A tile's rectangle in document pixels, cut off at the document's
    /// edges.
    pub fn doc_rect(&self, key: TileKey) -> [f32; 4] {
        let span = (TILE << key.level) as f32;
        let x0 = key.x as f32 * span;
        let y0 = key.y as f32 * span;
        [
            x0,
            y0,
            (x0 + span).min(self.width as f32),
            (y0 + span).min(self.height as f32),
        ]
    }

    /// The tile one level coarser that covers this one.
    pub fn parent(&self, key: TileKey) -> Option<TileKey> {
        (key.level < self.max_level()).then(|| TileKey {
            level: key.level + 1,
            x: key.x / 2,
            y: key.y / 2,
        })
    }
}

/// A document the canvas can draw: its pyramid, its bands, and any tile of
/// either. Tiles are asked for on worker threads.
/// What a tile holds where an input has no sample: a value below 0, which
/// Seiza's compositor reads as 0 and leaves a layer out by
/// (`seiza_compose::gpu::NO_SAMPLE`).
pub const NO_SAMPLE: f32 = -1.0;

pub trait TileSource: Send + Sync {
    /// The document's size and levels.
    fn pyramid(&self) -> Pyramid;

    /// The number of bands. Every tile has this many layers.
    fn bands(&self) -> usize;

    /// One tile: `bands` layers of `TILE` by `TILE` half-float samples, layer
    /// after layer. Samples outside the document are zero, and a place
    /// inside it where a band has no sample is [`NO_SAMPLE`].
    fn tile(&self, key: TileKey) -> Vec<u16>;

    /// The same tile as 32-bit floats, for a canvas that holds its tiles
    /// at that precision. A source that has only half floats gives them
    /// widened, which adds no precision.
    fn tile_float(&self, key: TileKey) -> Vec<f32> {
        self.tile(key)
            .iter()
            .map(|bits| half::f16::from_bits(*bits).to_f32())
            .collect()
    }

    /// A number for each band that tells its samples from any other
    /// band's: two bands with the same number, of two sources that are
    /// both alive, hold the same samples in every tile. A canvas given a
    /// new source keeps the layers of the leading bands the new source
    /// shares with the one before, and reads only the rest. With none,
    /// the default, every band is taken to be new.
    fn band_ids(&self) -> Vec<u64> {
        Vec::new()
    }

    /// The layers of one tile from band `from` on, as [`TileSamples::read`]
    /// gives the whole tile: for a canvas that has the bands before.
    fn tile_from(&self, key: TileKey, from: usize, float: bool) -> TileSamples {
        let skipped = TILE as usize * TILE as usize * from;
        match TileSamples::read(self, key, float) {
            TileSamples::Half(mut bits) => {
                bits.drain(..skipped.min(bits.len()));
                TileSamples::Half(bits)
            }
            TileSamples::Float(mut values) => {
                values.drain(..skipped.min(values.len()));
                TileSamples::Float(values)
            }
        }
    }
}

/// One tile's samples, at the precision the canvas holds its tiles in.
pub enum TileSamples {
    /// Half floats: about three significant digits.
    Half(Vec<u16>),
    /// 32-bit floats: twice the memory, and every sample as it was read.
    Float(Vec<f32>),
}

impl TileSamples {
    /// The tile `key` of `source`, as floats when `float`.
    pub fn read<S: TileSource + ?Sized>(source: &S, key: TileKey, float: bool) -> Self {
        if float {
            Self::Float(source.tile_float(key))
        } else {
            Self::Half(source.tile(key))
        }
    }
}

#[cfg(test)]
mod band_tests {
    use super::*;

    #[cfg(feature = "gpu")]
    #[test]
    fn a_missing_sample_is_marked_as_seiza_reads_it() {
        assert_eq!(NO_SAMPLE, seiza_compose::gpu::NO_SAMPLE);
    }

    /// A source of three bands, each tile's layer filled with its band's
    /// number.
    struct Numbered;

    impl TileSource for Numbered {
        fn pyramid(&self) -> Pyramid {
            Pyramid::for_size(TILE, TILE)
        }

        fn bands(&self) -> usize {
            3
        }

        fn tile(&self, _: TileKey) -> Vec<u16> {
            let plane = TILE as usize * TILE as usize;
            (0..3 * plane)
                .map(|at| half::f16::from_f32((at / plane) as f32).to_bits())
                .collect()
        }
    }

    /// A tile's later bands are the end of the whole tile, at either
    /// precision, and a source that names no bands shares none.
    #[test]
    fn a_tile_s_later_bands_are_the_end_of_the_tile() {
        let key = TileKey {
            level: 0,
            x: 0,
            y: 0,
        };
        let plane = TILE as usize * TILE as usize;
        match Numbered.tile_from(key, 1, false) {
            TileSamples::Half(bits) => {
                assert_eq!(bits.len(), 2 * plane);
                assert_eq!(bits[0], half::f16::from_f32(1.0).to_bits());
                assert_eq!(bits[2 * plane - 1], half::f16::from_f32(2.0).to_bits());
            }
            TileSamples::Float(_) => panic!("half floats were asked for"),
        }
        match Numbered.tile_from(key, 2, true) {
            TileSamples::Float(values) => {
                assert_eq!(values.len(), plane);
                assert!(values.iter().all(|value| *value == 2.0));
            }
            TileSamples::Half(_) => panic!("floats were asked for"),
        }
        // Past the last band there is nothing.
        match Numbered.tile_from(key, 5, true) {
            TileSamples::Float(values) => assert!(values.is_empty()),
            TileSamples::Half(_) => panic!("floats were asked for"),
        }
        assert!(Numbered.band_ids().is_empty());
    }
}
