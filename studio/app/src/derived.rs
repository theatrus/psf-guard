//! The planes worked out from the whole image, as the canvas reads them
//! and as Studio works them out while a person edits.
//!
//! What a plane holds and how it is worked out are in `psf-studio-scene`
//! (`derived`), which PSF Guard's server also builds. This file has the
//! canvas's source of tiles that adds the planes to the store's channels,
//! and the task that works a plane out on a thread of its own, with its
//! progress shown in the status line.

use crate::store_tiles::StoreTiles;
use psf_studio_render::synth::{TileKey, TILE};
use psf_studio_render::{Pyramid, TileSamples, TileSource};
pub use psf_studio_scene::derived::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// A store's channels, then planes worked out from it: what the canvas
/// draws once a plane is done.
pub struct DerivedSource {
    pub store: Arc<StoreTiles>,
    pub planes: Vec<Arc<DerivedPlane>>,
}

impl TileSource for DerivedSource {
    fn pyramid(&self) -> Pyramid {
        self.store.pyramid()
    }

    fn bands(&self) -> usize {
        self.store.bands() + self.planes.len()
    }

    fn tile(&self, key: TileKey) -> Vec<u16> {
        self.tile_float(key)
            .into_iter()
            .map(|value| half::f16::from_f32(value).to_bits())
            .collect()
    }

    fn tile_float(&self, key: TileKey) -> Vec<f32> {
        let plane = TILE as usize * TILE as usize;
        let mut out = self.store.tile_float(key);
        out.resize(plane * self.bands(), 0.0);
        let first = self.store.bands();
        for (index, derived) in self.planes.iter().enumerate() {
            let at = (first + index) * plane;
            derived.tile(key, &mut out[at..at + plane]);
        }
        out
    }

    /// The store's bands by the store they are in, and each plane by where
    /// it is kept: a plane is not changed once it is worked out.
    fn band_ids(&self) -> Vec<u64> {
        let store = Arc::as_ptr(&self.store);
        (0..self.store.bands())
            .map(|band| psf_studio_scene::store_tiles::store_band_id(store, band))
            .chain(
                self.planes
                    .iter()
                    .map(|plane| Arc::as_ptr(plane) as usize as u64),
            )
            .collect()
    }

    /// Planes alone are read from memory, with no read of the store.
    fn tile_from(&self, key: TileKey, from: usize, float: bool) -> TileSamples {
        let first = self.store.bands();
        let plane = TILE as usize * TILE as usize;
        let values = if from >= first {
            let planes = self.planes.get(from - first..).unwrap_or_default();
            let mut out = vec![0.0; plane * planes.len()];
            for (derived, layer) in planes.iter().zip(out.chunks_exact_mut(plane)) {
                derived.tile(key, layer);
            }
            out
        } else {
            let mut all = self.tile_float(key);
            all.drain(..plane * from);
            all
        };
        if float {
            TileSamples::Float(values)
        } else {
            TileSamples::Half(
                values
                    .into_iter()
                    .map(|value| half::f16::from_f32(value).to_bits())
                    .collect(),
            )
        }
    }
}

/// A plane being worked out.
pub struct DeriveTask {
    pub key: DerivedKey,
    /// The share done, in thousandths.
    pub progress: Arc<AtomicU32>,
    pub stop: Arc<AtomicBool>,
    pub done: Arc<Mutex<Option<Result<DerivedPlane, String>>>>,
    pub started: std::time::Instant,
}

impl DeriveTask {
    /// Works out the plane `key` names from `store`, each band read as
    /// `reads` gives it, on a thread of its own.
    ///
    /// With `kept`, the file the plane is kept in between sessions, the
    /// plane is read from it when it is there, and kept there once it is
    /// worked out. `wake` runs the window's tick once the task is done.
    pub fn start(
        store: Arc<StoreTiles>,
        key: DerivedKey,
        reads: Vec<BandRead>,
        kept: Option<std::path::PathBuf>,
        wake: super::studio::TickWake,
    ) -> Self {
        let progress = Arc::new(AtomicU32::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(Mutex::new(None));
        let task = Self {
            key: key.clone(),
            progress: progress.clone(),
            stop: stop.clone(),
            done: done.clone(),
            started: std::time::Instant::now(),
        };
        std::thread::Builder::new()
            .name("derive plane".into())
            .spawn(move || {
                let read = kept
                    .as_deref()
                    .and_then(|path| psf_studio_scene::derived::read_kept(path, &key));
                let result = match read {
                    Some(plane) => Ok(plane),
                    None => {
                        let result = work_out(&store, &key, &reads, &progress, &|| {
                            stop.load(Ordering::Relaxed)
                        });
                        if let (Ok(plane), Some(path)) = (&result, &kept) {
                            psf_studio_scene::derived::keep(path, plane);
                        }
                        result
                    }
                };
                *done.lock().expect("derived plane") = Some(result);
                wake.wake();
            })
            .expect("spawning a task");
        task
    }

    /// What the task does, for the status line.
    pub fn describe(&self) -> &'static str {
        match self.key.kind {
            DerivedKind::Luminance => "Measuring the luminance of red, green and blue",
            DerivedKind::Average => "Measuring the mean of red, green and blue",
            DerivedKind::Fine => "Measuring star cores",
            DerivedKind::ReducedStars { .. } => "Reducing stars",
            DerivedKind::StretchedStars { .. } => "Stretching stars",
            DerivedKind::StarTint { .. } => "Reading the stars' catalog colors",
            DerivedKind::File { .. } => "Reading a layer's file",
            DerivedKind::Tool { .. } => "Reading a tool's result",
        }
    }

    /// The share done, from 0 to 1.
    pub fn share(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }
}
