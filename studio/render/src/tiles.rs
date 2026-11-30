//! Tile production on worker threads and the GPU tile cache.

use crate::plan::{tiles_to_drop, FramePlan};
use crate::synth::{TileKey, TILE};
use crate::TileSamples;
use crate::TileSource;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

#[derive(Default)]
struct Requests {
    /// Tiles the current view wants, most urgent first.
    wanted: Vec<TileKey>,
    /// Tiles a worker is computing or that wait to be uploaded.
    claimed: HashSet<TileKey>,
    stop: bool,
}

/// Computes tiles off the UI thread. The view replaces the wanted list every
/// frame, so a tile the view has left is never started.
pub struct TileProducer {
    requests: Arc<(Mutex<Requests>, Condvar)>,
    finished: Receiver<(TileKey, TileSamples)>,
    workers: Vec<std::thread::JoinHandle<()>>,
    /// Microseconds spent computing tiles, and how many were computed.
    spent: Arc<(AtomicU64, AtomicU64)>,
}

impl TileProducer {
    /// `float` is whether the tiles are read as 32-bit floats.
    pub fn new(worker_count: usize, source: Arc<dyn TileSource>, float: bool) -> Self {
        let requests = Arc::new((Mutex::new(Requests::default()), Condvar::new()));
        let (sender, finished) = channel();
        let spent = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
        let workers = (0..worker_count)
            .map(|index| {
                let requests = requests.clone();
                let sender: Sender<(TileKey, TileSamples)> = sender.clone();
                let spent = spent.clone();
                let source = source.clone();
                std::thread::Builder::new()
                    .name(format!("tile-{index}"))
                    .spawn(move || worker(&requests, &sender, &spent, source.as_ref(), float))
                    .expect("spawning a tile worker")
            })
            .collect();
        Self {
            requests,
            finished,
            workers,
            spent,
        }
    }

    pub fn set_wanted(&self, wanted: Vec<TileKey>) {
        let (lock, wake) = &*self.requests;
        lock.lock().expect("tile requests").wanted = wanted;
        wake.notify_all();
    }

    /// Takes one finished tile. The caller uploads it and then calls
    /// [`Self::uploaded`].
    pub fn take_finished(&self) -> Option<(TileKey, TileSamples)> {
        self.finished.try_recv().ok()
    }

    pub fn uploaded(&self, key: TileKey) {
        self.requests
            .0
            .lock()
            .expect("tile requests")
            .claimed
            .remove(&key);
    }

    pub fn mean_tile_ms(&self) -> f32 {
        let micros = self.spent.0.load(Ordering::Relaxed) as f32;
        let count = self.spent.1.load(Ordering::Relaxed).max(1) as f32;
        micros / count / 1000.0
    }

    pub fn in_flight(&self) -> usize {
        self.requests.0.lock().expect("tile requests").claimed.len()
    }
}

impl Drop for TileProducer {
    fn drop(&mut self) {
        let (lock, wake) = &*self.requests;
        lock.lock().expect("tile requests").stop = true;
        wake.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn worker(
    requests: &(Mutex<Requests>, Condvar),
    sender: &Sender<(TileKey, TileSamples)>,
    spent: &(AtomicU64, AtomicU64),
    source: &dyn TileSource,
    float: bool,
) {
    let (lock, wake) = requests;
    loop {
        let key = {
            let mut guard = lock.lock().expect("tile requests");
            loop {
                if guard.stop {
                    return;
                }
                let next = guard
                    .wanted
                    .iter()
                    .copied()
                    .find(|key| !guard.claimed.contains(key));
                if let Some(key) = next {
                    guard.claimed.insert(key);
                    break key;
                }
                guard = wake.wait(guard).expect("tile requests");
            }
        };
        let started = Instant::now();
        let samples = TileSamples::read(source, key, float);
        spent
            .0
            .fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        spent.1.fetch_add(1, Ordering::Relaxed);
        if sender.send((key, samples)).is_err() {
            return;
        }
    }
}

pub struct GpuTile {
    pub bind_group: wgpu::BindGroup,
    _texture: wgpu::Texture,
    last_used: u64,
}

/// Tiles held on the GPU, within a byte budget. The tile least recently drawn
/// is dropped first. Pinned tiles are never dropped.
pub struct TileCache {
    tiles: HashMap<TileKey, GpuTile>,
    pinned: HashSet<TileKey>,
    budget_bytes: u64,
    /// The layers in every tile.
    bands: usize,
    /// Whether the tiles are 32-bit floats on the GPU, and half floats
    /// otherwise.
    float: bool,
}

impl TileCache {
    pub fn new(budget_bytes: u64, bands: usize, float: bool) -> Self {
        Self {
            tiles: HashMap::new(),
            pinned: HashSet::new(),
            budget_bytes,
            bands,
            float,
        }
    }

    /// The bytes one sample takes on the GPU.
    fn sample_bytes(&self) -> u32 {
        if self.float {
            4
        } else {
            2
        }
    }

    /// The bytes one tile takes on the GPU.
    pub fn tile_bytes(&self) -> u64 {
        TILE as u64 * TILE as u64 * self.bands as u64 * u64::from(self.sample_bytes())
    }

    pub fn contains(&self, key: TileKey) -> bool {
        self.tiles.contains_key(&key)
    }

    pub fn bytes(&self) -> u64 {
        self.tiles.len() as u64 * self.tile_bytes()
    }

    pub fn len(&self) -> usize {
        self.tiles.len()
    }

    pub fn pin(&mut self, key: TileKey) {
        self.pinned.insert(key);
    }

    pub fn get(&self, key: TileKey) -> Option<&GpuTile> {
        self.tiles.get(&key)
    }

    /// Marks a tile as drawn this frame and returns it.
    pub fn touch(&mut self, key: TileKey, frame: u64) -> Option<&GpuTile> {
        let tile = self.tiles.get_mut(&key)?;
        tile.last_used = frame;
        Some(tile)
    }

    pub fn insert(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        key: TileKey,
        samples: &TileSamples,
        frame: u64,
    ) {
        // The samples at the precision this cache holds: a tile read at
        // the other one is converted.
        let converted;
        let bytes: &[u8] = match (samples, self.float) {
            (TileSamples::Float(values), true) => bytemuck::cast_slice(values),
            (TileSamples::Half(bits), false) => bytemuck::cast_slice(bits),
            (TileSamples::Half(bits), true) => {
                let widened: Vec<f32> = bits
                    .iter()
                    .map(|bits| half::f16::from_bits(*bits).to_f32())
                    .collect();
                converted = bytemuck::cast_slice::<f32, u8>(&widened).to_vec();
                &converted
            }
            (TileSamples::Float(values), false) => {
                let narrowed: Vec<u16> = values
                    .iter()
                    .map(|value| half::f16::from_f32(*value).to_bits())
                    .collect();
                converted = bytemuck::cast_slice::<u16, u8>(&narrowed).to_vec();
                &converted
            }
        };
        let size = wgpu::Extent3d {
            width: TILE,
            height: TILE,
            depth_or_array_layers: self.bands as u32,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tile"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if self.float {
                wgpu::TextureFormat::R32Float
            } else {
                wgpu::TextureFormat::R16Float
            },
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(TILE * self.sample_bytes()),
                rows_per_image: Some(TILE),
            },
            size,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tile"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        self.tiles.insert(
            key,
            GpuTile {
                bind_group,
                _texture: texture,
                last_used: frame,
            },
        );
    }

    /// The tiles that are never dropped.
    pub fn pinned(&self) -> &HashSet<TileKey> {
        &self.pinned
    }

    /// How many tiles the budget holds.
    pub fn budget_tiles(&self) -> usize {
        (self.budget_bytes / self.tile_bytes().max(1)) as usize
    }

    /// Drops tiles until the cache fits its budget, as far as `plan`
    /// allows: a tile the frame needs, a pinned tile and a tile drawn in
    /// `frame` are kept even when the cache is over budget. See
    /// [`crate::plan::tiles_to_drop`].
    pub fn evict(&mut self, frame: u64, plan: &FramePlan) -> usize {
        let over = self.tiles.len().saturating_sub(self.budget_tiles());
        let drop = tiles_to_drop(
            self.tiles.iter().map(|(key, tile)| (*key, tile.last_used)),
            frame,
            over,
            plan,
            &self.pinned,
        );
        for key in &drop {
            self.tiles.remove(key);
        }
        drop.len()
    }
}
