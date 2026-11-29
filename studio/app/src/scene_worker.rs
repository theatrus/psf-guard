//! Building the canvas's scenes off the UI thread.
//!
//! A scene needs work on the CPU that can take long on a large picture:
//! each band's stretch analysis, a layered stretch's maps, Texture's noise
//! measure and the output stretches resolved from the picture. The UI
//! thread hands the worker what it needs, a snapshot of the document and
//! the view, and goes on; a newer request replaces one not yet started.
//! The worker writes the scenes to the canvas, which the render thread
//! draws, and leaves what the UI thread needs to know for it to pick up.

use super::panes::{balance_source, beneath_other_layers, needs_picture, sampled_scene, scene};
use super::{picture_patches, CanvasHandle, PictureRequest, Scene};
use crate::output_stretch::ResolvedChains;
use crate::store_tiles::{BandState, BandStretch, Bands};
use crate::studio_model::{Document, Place};
use seiza_stretch::StretchModel;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

/// What the worker builds scenes from.
pub(super) struct SceneJob {
    pub document: Document,
    pub band_info: Arc<Bands>,
    /// Changes when the bands' analyses must be made again: a new store,
    /// or new samples of it.
    pub bands_generation: u64,
    pub places: Vec<Place>,
    pub view_stretch: Vec<StretchModel>,
    pub picture_samples: Option<(u64, Arc<Vec<f32>>)>,
    pub scene_version: u64,
    /// The place the histogram counts: what the selected row's pane shows.
    /// `None` for a row with no histogram, such as a mask.
    pub histogram_place: Option<Place>,
    pub parity_wanted: bool,
    pub source_generation: u64,
    pub crop: Option<[f32; 4]>,
    pub document_size: (u32, u32),
    /// The store and the planes worked out from it, which the samples of
    /// what is beneath a stretch are rendered from.
    pub store: Option<std::path::PathBuf>,
    pub planes: Vec<Arc<crate::derived::DerivedPlane>>,
}

/// What the UI thread needs to know about the scenes last built.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SceneOutcome {
    /// The sampling of the combined picture the scenes ask for, if any.
    pub picture_wanted: Option<u64>,
    /// The sampling of the final picture the histogram asks for, if any.
    pub final_wanted: Option<u64>,
    /// The brightest value the final picture shows.
    pub final_peak: f32,
}

#[derive(Default)]
struct Pending {
    job: Option<SceneJob>,
    outcome: Option<SceneOutcome>,
    /// Whether the worker is building a job's scenes now.
    building: bool,
}

/// The thread that builds scenes, and what passes between it and the UI.
pub(super) struct SceneWorker {
    shared: Arc<(Mutex<Pending>, Condvar)>,
    beneath: Arc<BeneathSampler>,
    /// What the worker resolved in the background, for scenes built
    /// elsewhere: a sampling, an export, a tool's image.
    published: Arc<Mutex<crate::output_stretch::Resolved>>,
}

/// Samples of the picture beneath output stretches that have other layers
/// above them, rendered on the CPU at the patches the canvas samples, one
/// sampling at a time on a thread of its own.
#[derive(Default)]
struct BeneathSampler {
    state: Mutex<BeneathState>,
    /// Set when a sampling is done, until the UI rebuilds the scenes.
    fresh: std::sync::atomic::AtomicBool,
}

#[derive(Default)]
struct BeneathState {
    /// Samplings done, newest first, by the id of what they sampled.
    ready: Vec<(u64, Arc<Vec<f32>>)>,
    /// The id being sampled now.
    running: Option<u64>,
    /// The newest sampling asked for while another runs.
    queued: Option<BeneathJob>,
}

/// One job in the background: what it works out, by the id of what it is
/// worked out from.
struct BeneathJob {
    id: u64,
    work: Box<dyn FnOnce() -> Option<Vec<f32>> + Send>,
}

impl BeneathSampler {
    /// The samples of `id`, when they are done.
    fn ready(&self, id: u64) -> Option<Arc<Vec<f32>>> {
        let state = self.state.lock().expect("beneath samples");
        state
            .ready
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, samples)| samples.clone())
    }

    /// Starts sampling `job`, or keeps it to start next: the newest asked
    /// for wins.
    fn request(self: &Arc<Self>, job: BeneathJob) {
        let mut state = self.state.lock().expect("beneath samples");
        if state.running == Some(job.id) || state.ready.iter().any(|(id, _)| *id == job.id) {
            return;
        }
        if state.running.is_some() {
            state.queued = Some(job);
            return;
        }
        state.running = Some(job.id);
        drop(state);
        let sampler = self.clone();
        std::thread::Builder::new()
            .name("beneath samples".into())
            .spawn(move || sampler.run(job))
            .expect("spawning a sampling");
    }

    fn run(self: Arc<Self>, mut job: BeneathJob) {
        loop {
            let started = Instant::now();
            let id = job.id;
            let samples = (job.work)();
            if super::timing() {
                eprintln!(
                    "scenes: sampled what is beneath a stretch in {:.1} ms",
                    started.elapsed().as_secs_f64() * 1e3
                );
            }
            let mut state = self.state.lock().expect("beneath samples");
            if let Some(samples) = samples {
                state.ready.insert(0, (id, Arc::new(samples)));
                state.ready.truncate(8);
                self.fresh.store(true, std::sync::atomic::Ordering::Release);
            }
            match state.queued.take() {
                Some(next) => {
                    state.running = Some(next.id);
                    job = next;
                }
                None => {
                    state.running = None;
                    return;
                }
            }
        }
    }
}

/// `picture` at `patches`, rendered on the CPU from the store: red, green
/// and blue interleaved, patch after patch, as the canvas samples them.
/// `None` when the store cannot be read.
fn sample_patches(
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

impl SceneWorker {
    pub fn start(canvas: CanvasHandle) -> Self {
        let shared = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let worker = shared.clone();
        let beneath = Arc::new(BeneathSampler::default());
        let published = Arc::new(Mutex::new(crate::output_stretch::Resolved::default()));
        std::thread::Builder::new()
            .name("scenes".into())
            .spawn({
                let beneath = beneath.clone();
                let published = published.clone();
                move || run(&worker, &canvas, &beneath, &published)
            })
            .expect("spawning the scene worker");
        Self {
            shared,
            beneath,
            published,
        }
    }

    /// What the worker resolved in the background, as it was last.
    pub fn resolved(&self) -> crate::output_stretch::Resolved {
        self.published.lock().expect("published").clone()
    }

    /// Whether samples of what is beneath a stretch came in since this was
    /// last asked: the scenes are then built again.
    pub fn take_beneath_fresh(&self) -> bool {
        self.beneath
            .fresh
            .swap(false, std::sync::atomic::Ordering::AcqRel)
    }

    /// Asks for scenes; a request not started yet is replaced.
    pub fn submit(&self, job: SceneJob) {
        let (lock, wake) = &*self.shared;
        lock.lock().expect("scene worker").job = Some(job);
        wake.notify_one();
    }

    /// Whether a request waits or is being built.
    #[cfg(target_os = "macos")]
    pub fn busy(&self) -> bool {
        let pending = self.shared.0.lock().expect("scene worker");
        pending.job.is_some() || pending.building
    }

    /// What the worker last built, once.
    pub fn take_outcome(&self) -> Option<SceneOutcome> {
        self.shared.0.lock().expect("scene worker").outcome.take()
    }
}

/// The worker's own state, kept from one request to the next.
#[derive(Default)]
struct Caches {
    bands_generation: u64,
    source_generation: u64,
    /// Stretch analyses already made, by each band's state.
    analysed: Vec<(Vec<BandState>, Arc<Vec<BandStretch>>)>,
    /// The id of what the narrowband balance in `chains` was resolved
    /// from, with the bands' samples: `None` when it is not resolved for
    /// the samples in hand.
    balance_id: Option<u64>,
    chains: ResolvedChains,
    picture_wanted: Option<u64>,
    final_wanted: Option<u64>,
    final_peak: f32,
}

impl Caches {
    /// Called before a job reads anything kept. New samples of the bands,
    /// or a new store: every analysis is made again, and the balance is
    /// resolved again. Until it is, the canvas keeps the balance and the
    /// samples beneath stretches it has, unless they are of another store.
    fn follow_generations(&mut self, bands_generation: u64, source_generation: u64) {
        if self.bands_generation != bands_generation {
            self.bands_generation = bands_generation;
            self.analysed.clear();
            self.balance_id = None;
        }
        if self.source_generation != source_generation {
            self.source_generation = source_generation;
            self.chains.balance = None;
            self.chains.beneath.clear();
        }
    }

    fn analysis(&mut self, bands: &Bands, states: &[BandState]) -> Arc<Vec<BandStretch>> {
        if let Some((_, known)) = self.analysed.iter().find(|(at, _)| at == states) {
            return known.clone();
        }
        let started = Instant::now();
        let stretches = Arc::new(bands.stretches(states).unwrap_or_default());
        if super::timing() {
            eprintln!(
                "scenes: analysed the bands in {:.1} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
        }
        self.analysed
            .insert(0, (states.to_vec(), stretches.clone()));
        self.analysed.truncate(8);
        stretches
    }
}

fn run(
    shared: &(Mutex<Pending>, Condvar),
    canvas: &CanvasHandle,
    beneath: &Arc<BeneathSampler>,
    published: &Mutex<crate::output_stretch::Resolved>,
) {
    let mut caches = Caches {
        final_peak: 1.0,
        ..Caches::default()
    };
    loop {
        let job = {
            let (lock, wake) = shared;
            let mut pending = lock.lock().expect("scene worker");
            loop {
                if let Some(job) = pending.job.take() {
                    pending.building = true;
                    break job;
                }
                pending = wake.wait(pending).expect("scene worker");
            }
        };
        let started = Instant::now();
        // Scenes a newer request replaces are not drawn: they may be of a
        // store the canvas no longer shows.
        let superseded = || shared.0.lock().expect("scene worker").job.is_some();
        caches.follow_generations(job.bands_generation, job.source_generation);
        prepare_beneath(&job, &mut caches, beneath);
        prepare_balance(&job, &mut caches, beneath);
        *published.lock().expect("published") = caches.chains.resolved();
        let outcome = build(&job, &mut caches, canvas, &superseded);
        if super::timing() {
            eprintln!(
                "scenes: built in {:.1} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
        }
        let mut pending = shared.0.lock().expect("scene worker");
        pending.building = false;
        if let Some(outcome) = outcome {
            pending.outcome = Some(outcome);
        }
    }
}

/// Puts the samples of what is beneath each output stretch that has other
/// layers above it into the chains, bottom first, and asks for the first
/// sampling not done. A stretch above one still waiting waits too.
fn prepare_beneath(job: &SceneJob, caches: &mut Caches, sampler: &Arc<BeneathSampler>) {
    let wanted = beneath_other_layers(&job.document);
    caches
        .chains
        .beneath
        .retain(|step, _| wanted.contains(step));
    let Some(store) = job.store.clone() else {
        return;
    };
    let layers = job.document.layers();
    for (at, layer) in layers.iter().enumerate() {
        let Some(step) = layer.source.adjustment_step() else {
            continue;
        };
        if !wanted.contains(&step.id) {
            continue;
        }
        let needs = match &step.kind {
            crate::studio_model::StepKind::Operation { settings, .. } => {
                crate::output_stretch::config_of(settings)
                    .is_some_and(|config| crate::output_stretch::needs_samples(&config))
            }
            _ => false,
        };
        if !needs {
            continue;
        }
        // What is beneath it: the layers up to the one below it, or in a
        // group its members up to the one below it.
        let Some(below) = at
            .checked_sub(1)
            .filter(|below| layers[*below].group == layer.group)
        else {
            continue;
        };
        let subject = match layer.group {
            Some(_) => crate::studio_model::Subject::MembersUpTo(layers[below].id),
            None => crate::studio_model::Subject::LayersUpTo(layers[below].id),
        };
        let view = crate::studio_model::View {
            subject,
            up_to: crate::studio_model::UpTo::EndOf(crate::studio_model::StageKind::Combine),
            stretch: crate::studio_model::DisplayStretch::Document,
            own_until: None,
        };
        let (mut beneath, states) = scene(
            &job.document,
            &job.band_info,
            &view,
            job.scene_version,
            None,
            &mut caches.chains,
            &job.view_stretch,
        );
        // A stretch beneath this one waits for its samples first.
        if beneath
            .omitted
            .iter()
            .any(|words| words.ends_with(super::panes::SAMPLING_BENEATH))
        {
            return;
        }
        beneath.stretches = caches.analysis(&job.band_info, &states);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(
            &beneath.picture_id(
                job.source_generation,
                job.bands_generation,
                &states,
                job.crop,
            ),
            &mut hasher,
        );
        std::hash::Hash::hash(&beneath.finish_words(), &mut hasher);
        let id = std::hash::Hasher::finish(&hasher);
        match sampler.ready(id) {
            Some(samples) => {
                caches.chains.beneath.insert(step.id, (id, samples));
            }
            None => {
                let (patches, size) = picture_patches(patch_rect(job));
                let picture = beneath.picture(&[]);
                let planes = job.planes.clone();
                sampler.request(BeneathJob {
                    id,
                    work: Box::new(move || {
                        sample_patches(&picture, &store, planes, &patches, size)
                    }),
                });
                return;
            }
        }
    }
}

/// Puts the narrowband balance into the chains once it is resolved for the
/// stretches the final picture draws, and asks for it in the background
/// when it is not: H-alpha, OIII and SII at a quarter of the resolution,
/// each through its stretch, balanced as Seiza balances them.
fn prepare_balance(job: &SceneJob, caches: &mut Caches, sampler: &Arc<BeneathSampler>) {
    // A new store leaves the balance of the old one behind.
    let (mut picture, states) = scene(
        &job.document,
        &job.band_info,
        &Place::Final.view(),
        job.scene_version,
        None,
        &mut caches.chains,
        &job.view_stretch,
    );
    let Some(source) = balance_source(
        &job.document,
        &job.band_info,
        &picture.layer_bands,
        &picture.layer_stretches,
        &states,
    ) else {
        caches.chains.balance = None;
        caches.balance_id = None;
        return;
    };
    // The balance is resolved from the bands' samples as well: new samples
    // resolve it again, though the stretches are the same.
    let id = balance_id(source.id, job.bands_generation);
    if caches.balance_id == Some(id)
        && caches
            .chains
            .balance
            .as_ref()
            .is_some_and(|(known, _)| *known == source.id)
    {
        return;
    }
    if let Some(found) = sampler.ready(id) {
        // Background then midtone for each balanced band, NaN for one
        // left as it is.
        let list = source
            .channels
            .iter()
            .zip(found.chunks(2))
            .skip(1)
            .filter(|(_, curve)| curve.iter().all(|value| value.is_finite()))
            .map(|((band, _), curve)| (*band, curve[0], curve[1]))
            .collect();
        caches.chains.balance = Some((source.id, list));
        caches.balance_id = Some(id);
        return;
    }
    picture.stretches = caches.analysis(&job.band_info, &states);
    let transfers = picture.transfers(&[]);
    let reads: Option<Vec<(Vec<f32>, seiza_compose::picture::Transfer)>> = source
        .channels
        .iter()
        .map(|(band, row)| {
            Some((
                job.band_info.quarter_in(*band, &states)?,
                transfers.get(*row)?.clone(),
            ))
        })
        .collect();
    let Some(reads) = reads else {
        return;
    };
    let (width, height) = job.band_info.quarter_size();
    let options = source.options;
    sampler.request(BeneathJob {
        id,
        work: Box::new(move || balance_quarter(&reads, width, height, &options)),
    });
}

/// The id of a narrowband balance resolved from `source` with the bands'
/// samples of `bands_generation`.
fn balance_id(source: u64, bands_generation: u64) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&(source, bands_generation), &mut hasher);
    std::hash::Hasher::finish(&hasher)
}

/// The narrowband balance of H-alpha, OIII and maybe SII, each at a quarter
/// of the resolution through its stretch: for each band, the background
/// and midtone of its curve, or NaN for a band left as it is.
fn balance_quarter(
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

/// The scenes of `job`'s places, written to the canvas with the samplings
/// they ask for. `None` when a newer request replaces them before they are
/// written.
fn build(
    job: &SceneJob,
    caches: &mut Caches,
    canvas: &CanvasHandle,
    superseded: &dyn Fn() -> bool,
) -> Option<SceneOutcome> {
    let samples = job
        .picture_samples
        .as_ref()
        .map(|(id, samples)| (*id, samples.as_slice()));
    let probe = picture_request(job, caches);
    let mut chains = std::mem::take(&mut caches.chains);
    let scenes: Vec<Scene> = job
        .places
        .iter()
        .map(|place| {
            let (mut scene, states) = scene(
                &job.document,
                &job.band_info,
                &place.view(),
                job.scene_version,
                samples,
                &mut chains,
                &job.view_stretch,
            );
            // The stretch is applied to the corrected samples, so each
            // band's analysis follows its background strength.
            scene.stretches = caches.analysis(&job.band_info, &states);
            scene.note_refused_stretches(&job.band_info.names);
            scene.place = Some(place.clone());
            scene
        })
        .collect();
    // The histogram counts what the selected row's pane shows, as the GPU
    // draws it, at the patches the combined picture is sampled at.
    let final_request = job.histogram_place.as_ref().and_then(|place| {
        let picture = caches.picture_wanted?;
        let (mut scene, states) = scene(
            &job.document,
            &job.band_info,
            &place.view(),
            job.scene_version,
            samples,
            &mut chains,
            &job.view_stretch,
        );
        scene.stretches = caches.analysis(&job.band_info, &states);
        // The place's own layers, stretches and steps decide what is
        // counted, besides the combined picture its stretches may read.
        let shown = scene.picture_id(
            job.source_generation,
            job.bands_generation,
            &states,
            job.crop,
        );
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&(picture, shown), &mut hasher);
        std::hash::Hash::hash(
            &format!("{:?}{:?}{place:?}", scene.finish, scene.headroom),
            &mut hasher,
        );
        Some((std::hash::Hasher::finish(&hasher), scene))
    });
    caches.chains = chains;
    let mut final_probe: Option<Option<Arc<PictureRequest>>> = None;
    match final_request {
        Some((id, scene)) if caches.final_wanted != Some(id) => {
            caches.final_wanted = Some(id);
            caches.final_peak = seiza_compose::picture::Picture {
                finish: scene.finish.clone(),
                space: crate::canvas::WORKING_SPACE,
                headroom: scene.headroom,
                ..Default::default()
            }
            .peak();
            let (patches, size) = picture_patches(patch_rect(job));
            final_probe = Some(Some(Arc::new(PictureRequest {
                id,
                scene,
                source_generation: job.source_generation,
                crop: job.crop,
                patches,
                size,
            })));
        }
        Some(_) => {}
        None => {
            caches.final_wanted = None;
            final_probe = Some(None);
        }
    }
    let scenes = Arc::new(scenes);
    if superseded() {
        // The samplings asked for are asked again with the newer scenes.
        caches.picture_wanted = None;
        caches.final_wanted = None;
        return None;
    }
    canvas.edit_scenes(job.scene_version, |state| {
        if let Some(probe) = probe {
            state.probe = probe;
        }
        if let Some(final_probe) = final_probe {
            state.final_probe = final_probe;
        }
        state.scenes = scenes;
    });
    Some(SceneOutcome {
        picture_wanted: caches.picture_wanted,
        final_wanted: caches.final_wanted,
        final_peak: caches.final_peak,
    })
}

/// The part of the document the picture's samples are read from.
fn patch_rect(job: &SceneJob) -> [f32; 4] {
    let (width, height) = job.document_size;
    job.crop.unwrap_or([0.0, 0.0, width as f32, height as f32])
}

/// The sampling of the combined picture the document asks for: `None` when
/// it asks for the one in hand, `Some(None)` when it asks for none.
#[allow(clippy::option_option)]
fn picture_request(job: &SceneJob, caches: &mut Caches) -> Option<Option<Arc<PictureRequest>>> {
    let wanted = needs_picture(&job.document) || job.histogram_place.is_some() || job.parity_wanted;
    if !wanted {
        return caches.picture_wanted.take().map(|_| None);
    }
    // Stretches beneath other layers are drawn in the sampled picture, from
    // the samples of what is beneath them. The picture is sampled beneath
    // the steps on top that read the samples.
    let mut chains = ResolvedChains::from_resolved(&caches.chains.resolved());
    let (mut scene, states) = sampled_scene(
        &job.document,
        &job.band_info,
        job.scene_version,
        &mut chains,
        &job.view_stretch,
    );
    scene.stretches = caches.analysis(&job.band_info, &states);
    let (patches, size) = picture_patches(patch_rect(job));
    let id = scene.picture_id(
        job.source_generation,
        job.bands_generation,
        &states,
        job.crop,
    );
    if caches.picture_wanted == Some(id) {
        return None;
    }
    caches.picture_wanted = Some(id);
    Some(Some(Arc::new(PictureRequest {
        id,
        scene,
        source_generation: job.source_generation,
        crop: job.crop,
        patches,
        size,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// New samples of the bands make the analyses and the balance again;
    /// a new store also drops the balance and the samples beneath
    /// stretches, which are of the store before.
    #[test]
    fn new_samples_and_a_new_store_are_followed_before_a_job_reads_them() {
        let mut caches = Caches::default();
        caches
            .analysed
            .push((Vec::new(), Arc::new(Vec::<BandStretch>::new())));
        caches.balance_id = Some(balance_id(3, 0));
        caches.chains.balance = Some((3, vec![(1, 0.1, 0.2)]));
        caches
            .chains
            .beneath
            .insert(uuid::Uuid::new_v4(), (5, Arc::new(Vec::new())));
        caches.follow_generations(1, 0);
        assert!(caches.analysed.is_empty());
        assert_eq!(caches.balance_id, None);
        // The same store: the balance and samples in hand are drawn until
        // new ones are resolved.
        assert!(caches.chains.balance.is_some());
        assert_eq!(caches.chains.beneath.len(), 1);
        caches.follow_generations(1, 1);
        assert!(caches.chains.balance.is_none());
        assert!(caches.chains.beneath.is_empty());
        // The balance's id differs for the samples of each generation.
        assert_ne!(balance_id(3, 0), balance_id(3, 1));
    }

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
