//! Correcting what the canvas resolves from patches of the picture.
//!
//! An Output stretch resolved from the picture and Texture's noise are
//! measured from samples of the picture. The canvas reads 64 patches back
//! from the GPU, which is fast enough to follow a slider. An export
//! measures the whole picture on the CPU
//! (`psf_studio_scene::render::render_document`), which is exact and takes
//! seconds on a large picture.
//!
//! So that the canvas shows what an export writes, Studio measures the
//! whole picture in the background once the canvas has settled: the same
//! picture the canvas sampled, rendered on the CPU by the shared crate
//! (`resolve_from_whole_picture`). When what it gives differs from what
//! the patches gave by more than a threshold
//! (`ResolveDifference::needs_correction`), the canvas draws with the
//! whole picture's values from then on. They stay until the picture
//! beneath the steps changes, so the canvas does not go back and forth.
//! When the difference is within the threshold the canvas keeps what the
//! patches gave, and nothing on screen changes.
//!
//! Nothing here waits on the UI thread, and a measure for a picture that
//! has changed since is stopped.

use super::Studio;
use crate::output_stretch::{ExactPicture, Resolved, ResolvedChains};
use crate::store_tiles::{BandState, BandStretch, Bands};
use crate::studio_model::{Document, Place};
use psf_studio_core::tools::host::CancelSignal;
use psf_studio_scene::render::{
    measured_region, resolve_difference, resolve_from_whole_picture, ResolveDifference,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the picture and its steps must stay as they are before the
/// whole picture is measured, so a slider being dragged starts nothing.
const SETTLE: Duration = Duration::from_millis(700);

/// Each band's stretch analysis, for the bands' states it was made for.
type Analysed = (Vec<BandState>, Arc<Vec<BandStretch>>);

/// What a measure of the whole picture found.
struct Measured {
    exact: ExactPicture,
    difference: ResolveDifference,
}

/// A measure under way.
struct Task {
    /// What is measured: see [`ExactResolve::wanted`].
    signature: u64,
    stop: Arc<AtomicBool>,
    done: Arc<Mutex<Option<Result<Measured, String>>>>,
}

/// The state of the correction for the picture the canvas shows.
#[derive(Default)]
pub(super) struct ExactResolve {
    /// The scenes' version when the signature was last worked out.
    seen_version: Option<u64>,
    /// What the canvas resolves from samples now, as a number that changes
    /// when the sampled picture or any step of the picture does, and when
    /// it was first seen. `None` when the document reads no samples.
    wanted: Option<(u64, Instant)>,
    task: Option<Task>,
    /// The signature last measured, and what was found: how far the
    /// patches' values were from the whole picture's, and whether the
    /// canvas draws with the whole picture's.
    settled: Option<(u64, ResolveDifference, bool)>,
}

impl ExactResolve {
    /// Whether a measure of the whole picture is waiting to start or under
    /// way, so the canvas may still change.
    pub(super) fn pending(&self) -> bool {
        self.wanted
            .is_some_and(|(wanted, _)| self.settled.is_none_or(|(known, ..)| known != wanted))
    }

    /// The last comparison, as the control socket reports it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn report(&self) -> serde_json::Value {
        match self.settled {
            Some((_, difference, corrected)) => serde_json::json!({
                "measured": true,
                "pending": self.pending(),
                "stretch_difference": difference.stretch,
                "noise_difference": difference.noise,
                "stretch_threshold": ResolveDifference::STRETCH_THRESHOLD,
                "noise_threshold": ResolveDifference::NOISE_THRESHOLD,
                "corrected": corrected,
            }),
            None => serde_json::json!({ "measured": false, "pending": self.pending() }),
        }
    }

    fn stop_task(&mut self) {
        if let Some(task) = self.task.take() {
            task.stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Studio {
    /// Starts, follows and takes in the measure of the whole picture for
    /// what the canvas shows. Called a few times a second.
    pub(super) fn follow_exact_resolve(&mut self) {
        self.note_what_is_resolved();
        // A measure of what the canvas no longer shows is stopped.
        let wanted = self.exact.wanted;
        if self
            .exact
            .task
            .as_ref()
            .is_some_and(|task| Some(task.signature) != wanted.map(|(signature, _)| signature))
        {
            self.exact.stop_task();
        }
        let done = self
            .exact
            .task
            .as_ref()
            .and_then(|task| task.done.lock().expect("whole-picture measure").take());
        if let Some(result) = done {
            let task = self.exact.task.take().expect("a task");
            match result {
                Ok(measured) => {
                    let corrected = measured.difference.needs_correction();
                    self.exact.settled = Some((task.signature, measured.difference, corrected));
                    if super::timing() {
                        eprintln!(
                            "exact: stretch differs by {:.5}, noise by {:.3}; corrected: {corrected}",
                            measured.difference.stretch, measured.difference.noise
                        );
                    }
                    if corrected {
                        let exact = Arc::new(measured.exact);
                        self.scene_worker.set_exact(Some(exact.clone()));
                        self.resolved_chains.exact = Some(exact);
                        self.refresh_canvas();
                        // The scenes' version moved; what is resolved did
                        // not.
                        self.exact.seen_version = Some(self.scene_version);
                    }
                }
                // Not measured, as when a plane could not be worked out:
                // the canvas keeps what its patches gave, and the picture
                // is measured again once it or its steps change.
                Err(error) => {
                    if super::timing() {
                        eprintln!("exact: not measured: {error}");
                    }
                    self.exact.settled =
                        Some((task.signature, ResolveDifference::default(), false));
                }
            }
        }
        let Some((signature, since)) = self.exact.wanted else {
            return;
        };
        if self.exact.task.is_some()
            || self
                .exact
                .settled
                .is_some_and(|(known, ..)| known == signature)
            || since.elapsed() < SETTLE
        {
            return;
        }
        self.start_exact_resolve(signature);
    }

    /// Works out what the canvas resolves from samples now, once per
    /// version of the scenes.
    fn note_what_is_resolved(&mut self) {
        if self.exact.seen_version == Some(self.scene_version) {
            return;
        }
        // The canvas must show the sampling it asked for, with every plane
        // worked out and each band analysed from the whole image, before
        // the picture is worth measuring.
        let sampled = self
            .picture_samples
            .as_ref()
            .map(|(id, _)| *id)
            .filter(|id| self.picture_wanted == Some(*id));
        let ready = self.store_path().is_some()
            && !self.scene_worker.busy()
            && self.derive_tasks.is_empty()
            && self.whole_samples.is_none()
            && super::panes::needs_picture(&self.document);
        let Some(id) = sampled.filter(|_| ready) else {
            if !super::panes::needs_picture(&self.document) {
                self.exact.wanted = None;
                self.exact.seen_version = Some(self.scene_version);
            }
            return;
        };
        self.exact.seen_version = Some(self.scene_version);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&id, &mut hasher);
        std::hash::Hash::hash(
            &format!(
                "{:?}{:?}{:?}",
                self.document.picture_steps().collect::<Vec<_>>(),
                self.places,
                self.bands_generation
            ),
            &mut hasher,
        );
        let signature = std::hash::Hasher::finish(&hasher);
        if self.exact.wanted.map(|(known, _)| known) != Some(signature) {
            self.exact.wanted = Some((signature, Instant::now()));
        }
    }

    fn start_exact_resolve(&mut self, signature: u64) {
        let (Some(store), Some((id, samples))) =
            (self.band_info.store.clone(), self.picture_samples.clone())
        else {
            return;
        };
        let size = self.canvas.read(|shared| shared.canvas.document_size);
        let region = measured_region(self.document.crop, self.band_info.automatic_crop, size);
        let document = self.document.clone();
        let bands = self.band_info.clone();
        let planes = self.derived.clone();
        let places = self.places.clone();
        let mut resolved = self.scene_worker.resolved();
        resolved.exact = None;
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(Mutex::new(None));
        let (halt, result) = (stop.clone(), done.clone());
        std::thread::Builder::new()
            .name("whole-picture measure".into())
            .spawn(move || {
                let started = Instant::now();
                let measured = measure(
                    &document, &bands, store, &planes, &resolved, &places, region, id, &samples,
                    halt,
                );
                if super::timing() {
                    eprintln!(
                        "exact: measured the whole picture in {:.1} ms",
                        started.elapsed().as_secs_f64() * 1e3
                    );
                }
                *result.lock().expect("whole-picture measure") = Some(measured);
            })
            .expect("spawning a measure");
        self.exact.task = Some(Task {
            signature,
            stop,
            done,
        });
    }
}

/// What the whole picture gives for the steps `places` draw, and how far
/// the canvas's `samples` of sampling `id` are from it.
#[allow(clippy::too_many_arguments)]
fn measure(
    document: &Document,
    bands: &Arc<Bands>,
    store: Arc<crate::store_tiles::StoreTiles>,
    planes: &[Arc<crate::derived::DerivedPlane>],
    resolved: &Resolved,
    places: &[Place],
    region: seiza_compose::ReferenceRegion,
    id: u64,
    samples: &[f32],
    stop: Arc<AtomicBool>,
) -> Result<Measured, String> {
    let analysed: Mutex<Vec<Analysed>> = Mutex::new(Vec::new());
    let analysis = |states: &[BandState]| {
        let mut analysed = analysed.lock().expect("analyses");
        if let Some((_, known)) = analysed.iter().find(|(at, _)| at == states) {
            return known.clone();
        }
        let stretches = Arc::new(bands.stretches(states).unwrap_or_default());
        analysed.push((states.to_vec(), stretches.clone()));
        stretches
    };
    let exact = resolve_from_whole_picture(
        document,
        bands,
        store,
        planes,
        resolved,
        places,
        region,
        id,
        &analysis,
        &CancelSignal::from(stop),
    )?;
    // What the canvas resolved from its patches: the same scenes, built
    // with the patches as the picture's samples.
    let mut chains = ResolvedChains::from_resolved(resolved);
    for place in places {
        super::panes::scene(
            document,
            bands,
            &place.view(),
            0,
            Some((id, samples)),
            &mut chains,
            &[],
        );
    }
    let difference = resolve_difference(&chains.resolved_from(id), &exact);
    Ok(Measured { exact, difference })
}
