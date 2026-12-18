//! Building the canvas's scenes off the UI thread.
//!
//! A scene needs work on the CPU that can take long on a large picture:
//! each band's stretch analysis, a layered stretch's maps, Texture's noise
//! measure and the output stretches resolved from the picture. The UI
//! thread hands the worker what it needs, a snapshot of the document and
//! the view, and goes on; a newer request replaces one not yet started.
//! The worker writes the scenes to the canvas, which the render thread
//! draws, and leaves what the UI thread needs to know for it to pick up.

use super::panes::{
    balance_source, needs_picture, sampled_scene, scene, stretches_sampled_beneath,
};
use super::{picture_patches, CanvasHandle, PictureRequest, Scene, TickWake};
use crate::output_stretch::ResolvedChains;
use crate::store_tiles::{BandState, BandStretch, Bands};
use crate::studio_model::{Document, Place};
use psf_studio_scene::sampling::{balance_id, balance_quarter, sample_patches};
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
    /// What the second window's panes show, left to right; none while
    /// that window is closed.
    pub second_places: Vec<Place>,
    pub view_stretch: Vec<StretchModel>,
    pub picture_samples: Option<(u64, Arc<Vec<f32>>)>,
    /// The last few samplings the UI read, newest first: the one of the
    /// picture the scenes ask for is drawn with at once.
    pub kept_samples: Vec<(u64, Arc<Vec<f32>>)>,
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
#[derive(Clone, Debug, Default)]
pub(super) struct SceneOutcome {
    /// The sampling of the combined picture the scenes ask for, if any.
    pub picture_wanted: Option<u64>,
    /// The sampling of the final picture the histogram asks for, if any.
    pub final_wanted: Option<u64>,
    /// The version of the scenes built.
    pub scene_version: u64,
    /// The brightest value the final picture shows.
    pub final_peak: f32,
    /// The planes the scenes wait for and read. `None` when a newer
    /// request came before they were listed: its scenes list them.
    pub planes: Option<Arc<super::tools::ScenePlanes>>,
}

#[derive(Default)]
struct Pending {
    job: Option<SceneJob>,
    outcome: Option<SceneOutcome>,
    /// Whether the worker is building a job's scenes now.
    building: bool,
}

impl Pending {
    fn busy(&self) -> bool {
        self.job.is_some() || self.building || self.outcome.is_some()
    }
}

/// The thread that builds scenes, and what passes between it and the UI.
pub(super) struct SceneWorker {
    shared: Arc<(Mutex<Pending>, Condvar)>,
    beneath: Arc<BeneathSampler>,
    /// What the worker resolved in the background, for scenes built
    /// elsewhere: a sampling, an export, a tool's image.
    published: Arc<Mutex<crate::output_stretch::Resolved>>,
    /// What the whole picture gave for one sampling of it, which the
    /// scenes are drawn with in place of that sampling's patches: see
    /// `exact_resolve.rs`.
    exact: ExactSlot,
}

/// The whole picture's values the scenes are drawn with, when there are
/// any.
type ExactSlot = Arc<Mutex<Option<Arc<crate::output_stretch::ExactPicture>>>>;

/// Samples of the picture beneath output stretches that have other layers
/// above them, rendered on the CPU at the patches the canvas samples, one
/// sampling at a time on a thread of its own.
struct BeneathSampler {
    state: Mutex<BeneathState>,
    /// Set when a sampling is done, until the UI rebuilds the scenes.
    fresh: std::sync::atomic::AtomicBool,
    /// Runs the window's tick when a sampling is done.
    wake: TickWake,
}

/// How many samplings the sampler keeps after the scenes have taken them,
/// so a picture returned to, as after Undo, is not sampled again. What a
/// document draws with now is held by the scenes' chains
/// ([`beneath_in_hand`]), however many samplings that is.
const SAMPLINGS_KEPT: usize = 8;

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

    /// Keeps the samples of `id`, now done, and notes that the scenes are
    /// to be built again with them.
    fn finished(&self, id: u64, samples: Vec<f32>) {
        let mut state = self.state.lock().expect("beneath samples");
        state.ready.insert(0, (id, Arc::new(samples)));
        state.ready.truncate(SAMPLINGS_KEPT);
        self.fresh.store(true, std::sync::atomic::Ordering::Release);
        self.wake.wake();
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
            if let Some(samples) = samples {
                self.finished(id, samples);
            }
            let mut state = self.state.lock().expect("beneath samples");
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

impl SceneWorker {
    /// Starts the worker. `wake` runs the window's tick when scenes are
    /// built, so the UI takes what they ask for at once.
    pub fn start(canvas: CanvasHandle, wake: TickWake) -> Self {
        let shared = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let worker = shared.clone();
        let beneath = Arc::new(BeneathSampler {
            state: Mutex::default(),
            fresh: std::sync::atomic::AtomicBool::default(),
            wake: wake.clone(),
        });
        let published = Arc::new(Mutex::new(crate::output_stretch::Resolved::default()));
        let exact = ExactSlot::default();
        std::thread::Builder::new()
            .name("scenes".into())
            .spawn({
                let beneath = beneath.clone();
                let published = published.clone();
                let exact = exact.clone();
                move || run(&worker, &canvas, &beneath, &published, &exact, &wake)
            })
            .expect("spawning the scene worker");
        Self {
            shared,
            beneath,
            published,
            exact,
        }
    }

    /// Draws the scenes built from now on with `exact` in place of what
    /// the patches of its sampling give.
    pub fn set_exact(&self, exact: Option<Arc<crate::output_stretch::ExactPicture>>) {
        *self.exact.lock().expect("exact values") = exact;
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

    /// Whether a request waits or is being built, or the UI thread has not
    /// yet taken what the last one asks for: until it has, it does not
    /// know which samplings the scenes wait for.
    pub fn busy(&self) -> bool {
        self.shared.0.lock().expect("scene worker").busy()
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
    exact: &ExactSlot,
    wake: &TickWake,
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
        caches.chains.exact = exact.lock().expect("exact values").clone();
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
        drop(pending);
        wake.wake();
    }
}

/// Puts the samples each output stretch of a part of the picture is
/// resolved from into the chains, bottom first, and asks for the first
/// sampling not done. A stretch above one still waiting waits too.
///
/// The samples are read with no view stretch, as an export reads them: an
/// input with no Stretch step is linear under the stretch.
fn prepare_beneath(job: &SceneJob, caches: &mut Caches, sampler: &Arc<BeneathSampler>) {
    let wanted = stretches_sampled_beneath(&job.document);
    caches
        .chains
        .beneath
        .retain(|step, _| wanted.contains(step));
    let Some(store) = job.store.clone() else {
        return;
    };
    for (step, view) in psf_studio_scene::render::beneath_views(&job.document) {
        let (mut beneath, states) = scene(
            &job.document,
            &job.band_info,
            &view,
            job.scene_version,
            None,
            &mut caches.chains,
            &[],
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
        if !beneath_in_hand(&mut caches.chains, sampler, step, id) {
            let (patches, size) = picture_patches(patch_rect(job));
            let picture = beneath.picture(&[]);
            let planes = job.planes.clone();
            sampler.request(BeneathJob {
                id,
                work: Box::new(move || sample_patches(&picture, &store, planes, &patches, size)),
            });
            return;
        }
    }
}

/// Whether the chains hold the samples of sampling `id` for the stretch
/// `step`, taking them from the sampler when it has them. When neither
/// has them, the sampling is yet to be done.
///
/// The chains are asked first. The sampler keeps only the last few
/// samplings, so a document with more stretches than that would otherwise
/// find its first sampling gone, sample it again, build the scenes again
/// and never settle.
fn beneath_in_hand(
    chains: &mut ResolvedChains,
    sampler: &BeneathSampler,
    step: uuid::Uuid,
    id: u64,
) -> bool {
    if chains
        .beneath
        .get(&step)
        .is_some_and(|(known, _)| *known == id)
    {
        return true;
    }
    match sampler.ready(id) {
        Some(samples) => {
            chains.beneath.insert(step, (id, samples));
            true
        }
        None => false,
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
        let list = psf_studio_scene::render::balance_curves(&source.channels, &found);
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

/// The scenes of `job`'s places, written to the canvas with the samplings
/// they ask for. `None` when a newer request replaces them before they are
/// written.
fn build(
    job: &SceneJob,
    caches: &mut Caches,
    canvas: &CanvasHandle,
    superseded: &dyn Fn() -> bool,
) -> Option<SceneOutcome> {
    let probe = picture_request(job, caches);
    // A sampling of the picture asked for that was read before, as when a
    // row is selected again, is drawn with now. Otherwise the last sampling
    // stands in until the new one is read.
    let samples = job
        .kept_samples
        .iter()
        .find(|(id, _)| Some(*id) == caches.picture_wanted)
        .or(job.picture_samples.as_ref())
        .map(|(id, samples)| (*id, samples.as_slice()));
    let mut chains = std::mem::take(&mut caches.chains);
    let mut scene_of = |place: &Place| {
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
        scene.note_refused_stretches(&job.document, &job.band_info.names);
        scene.place = Some(place.clone());
        scene
    };
    let scenes: Vec<Scene> = job.places.iter().map(&mut scene_of).collect();
    let second_scenes: Vec<Scene> = job.second_places.iter().map(&mut scene_of).collect();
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
    let drawn = canvas.edit_scenes(job.scene_version, |state, second| {
        if let Some(second) = second.filter(|_| !second_scenes.is_empty()) {
            // After its window was divided another way, or shows
            // something else, the picture is fitted to a pane again, now
            // that the panes are known. A change of selection alone
            // keeps the view, as it does in the main window.
            second.scenes = Arc::new(second_scenes);
            if std::mem::take(&mut second.refit) {
                second.fit_as(state);
            }
        }
        if let Some(probe) = probe {
            state.probe = probe;
        }
        if let Some(final_probe) = final_probe {
            state.final_probe = final_probe;
        }
        state.scenes = scenes;
        (
            state.scenes.clone(),
            [state.probe.clone(), state.final_probe.clone()],
        )
    });
    // The planes the scenes read are listed once the canvas has the
    // scenes, so listing them does not hold up drawing them.
    let planes = (!superseded()).then(|| {
        let started = Instant::now();
        let planes = super::tools::ScenePlanes::list(
            &drawn.0,
            drawn.1.iter().flatten().map(|probe| &probe.scene),
        );
        if super::timing() {
            eprintln!(
                "scenes: listed the planes they read in {:.1} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
        }
        Arc::new(planes)
    });
    Some(SceneOutcome {
        picture_wanted: caches.picture_wanted,
        final_wanted: caches.final_wanted,
        scene_version: job.scene_version,
        final_peak: caches.final_peak,
        planes,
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

    /// Studio is not idle between the worker finishing scenes and the UI
    /// thread learning which samplings they ask for.
    #[test]
    fn the_worker_is_busy_until_its_outcome_is_taken() {
        let mut pending = Pending::default();
        assert!(!pending.busy());
        pending.building = true;
        assert!(pending.busy());
        pending.building = false;
        pending.outcome = Some(SceneOutcome::default());
        assert!(pending.busy());
        pending.outcome.take();
        assert!(!pending.busy());
    }

    /// A document with more stretches sampled from beneath than the
    /// sampler keeps settles: each is sampled once, and a job that finds
    /// every sampling in hand asks for none. `prepare_beneath` asks for
    /// the first sampling not in hand and stops, and a sampling that
    /// finishes builds the scenes again.
    #[test]
    fn more_samplings_than_the_sampler_keeps_settle() {
        let steps: Vec<(uuid::Uuid, u64)> = (0..SAMPLINGS_KEPT as u64 + 4)
            .map(|id| (uuid::Uuid::new_v4(), 100 + id))
            .collect();
        let sampler = BeneathSampler {
            state: Mutex::default(),
            fresh: std::sync::atomic::AtomicBool::default(),
            wake: TickWake::new().0,
        };
        let mut chains = ResolvedChains::default();
        let mut sampled = 0;
        let mut settled = false;
        for _job in 0..steps.len() * 4 {
            let waiting = steps
                .iter()
                .find(|(step, id)| !beneath_in_hand(&mut chains, &sampler, *step, *id));
            match waiting {
                // The sampler's thread samples it, and the scenes are
                // built again.
                Some((_, id)) => {
                    sampler.finished(*id, vec![0.0; 3]);
                    sampled += 1;
                }
                None => {
                    settled = true;
                    break;
                }
            }
        }
        assert!(settled, "still sampling after {sampled} samplings");
        assert_eq!(sampled, steps.len());
        assert_eq!(chains.beneath.len(), steps.len());
        // A stretch whose picture beneath changed is sampled again.
        let (step, id) = steps[0];
        assert!(!beneath_in_hand(&mut chains, &sampler, step, id + 1_000));
    }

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
}
