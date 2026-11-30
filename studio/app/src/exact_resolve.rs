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
//! # When the whole picture is measured again
//!
//! A measure belongs to what was measured ([`Wanted::picture`]): the
//! sampled picture, the picture's steps and the bands' samples. Which rows
//! the panes show is not part of it. The last few measures are kept
//! ([`ExactResolve::kept`]), so:
//!
//! - Selecting another row measures nothing when the panes then ask for
//!   resolves the kept measure already holds. A thread builds the panes'
//!   scenes from the patches and from the kept measure and compares the
//!   two, which takes milliseconds ([`known_for`]).
//! - Returning to panes compared before starts no thread at all.
//! - The whole picture is rendered again only when a pane asks for a
//!   resolve the kept measure lacks, such as the chain of output stretches
//!   up to a step no pane showed before. What that render gives is added
//!   to the kept measure.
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

/// How many pictures' measures are kept, newest first.
const KEPT: usize = 4;

/// How many sets of panes a kept measure remembers its comparison for.
const COMPARED: usize = 16;

/// What the canvas resolves from samples now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wanted {
    /// What is measured, as a number that changes when the sampled
    /// picture, a step of the picture or the bands' samples change.
    picture: u64,
    /// The places the panes show, as a number. The places decide which
    /// resolves the scenes ask the measure for; they do not change what
    /// is measured.
    places: u64,
}

impl Wanted {
    /// - `id`: the sampling of the picture the canvas shows.
    /// - `steps`: the picture's steps, as text.
    /// - `places`: what each pane shows.
    /// - `bands_generation`: changes with the bands' samples.
    fn of(id: u64, steps: &str, places: &[Place], bands_generation: u64) -> Self {
        use std::hash::{Hash, Hasher};
        let mut picture = std::collections::hash_map::DefaultHasher::new();
        (id, steps, bands_generation).hash(&mut picture);
        let mut shown = std::collections::hash_map::DefaultHasher::new();
        format!("{places:?}").hash(&mut shown);
        Self {
            picture: picture.finish(),
            places: shown.finish(),
        }
    }
}

/// What a measure of the whole picture found.
struct Measured {
    /// Everything measured of this picture so far.
    exact: Arc<ExactPicture>,
    /// How far the patches' values are from it for the panes compared.
    difference: ResolveDifference,
}

/// One picture's measure, kept so the same picture is not measured twice.
struct Kept {
    picture: u64,
    exact: Arc<ExactPicture>,
    /// The sets of panes compared with it, each with what was found.
    compared: Vec<(u64, ResolveDifference)>,
}

/// A measure or a comparison under way.
struct Task {
    wanted: Wanted,
    stop: Arc<AtomicBool>,
    /// Set by the thread once it renders the whole picture. A comparison
    /// with a kept measure renders nothing unless the measure lacks a
    /// resolve the panes ask for.
    rendering: Arc<AtomicBool>,
    done: Arc<Mutex<Option<Result<Measured, String>>>>,
}

/// What to do next for the picture the canvas shows.
#[derive(Debug)]
enum Next {
    /// Nothing: no samples are read, a task runs, the answer is known, or
    /// the picture has not stayed as it is for long enough.
    Nothing,
    /// These panes were compared with the kept measure before.
    Known(ResolveDifference, Arc<ExactPicture>),
    /// The picture is measured; compare these panes with the measure.
    Compare(Arc<ExactPicture>),
    /// Measure the whole picture.
    Measure,
}

/// The state of the correction for the picture the canvas shows.
#[derive(Default)]
pub(super) struct ExactResolve {
    /// The scenes' version when [`Self::wanted`] was last worked out.
    seen_version: Option<u64>,
    /// What the canvas resolves from samples now, and when that picture
    /// was first seen. `None` when the document reads no samples.
    wanted: Option<(Wanted, Instant)>,
    /// Whether the canvas has moved on from [`Self::wanted`] to a picture
    /// that is not ready to measure: a new sampling, a plane or the scenes
    /// are still being worked out. Nothing starts while it is set, because
    /// a measure reads the document and the samples as they are when it
    /// starts, and would be kept as the measure of the picture before.
    stale: bool,
    task: Option<Task>,
    /// What was last compared, and what was found: how far the patches'
    /// values were from the whole picture's, and whether the canvas draws
    /// with the whole picture's.
    settled: Option<(Wanted, ResolveDifference, bool)>,
    /// The measures of the last few pictures, newest first.
    kept: Vec<Kept>,
    /// The measure the scene worker was last told to draw with.
    drawn_with: Option<Arc<ExactPicture>>,
}

impl ExactResolve {
    /// Whether a measure of the whole picture or a comparison with one is
    /// waiting to start or under way, so the canvas may still change.
    pub(super) fn pending(&self) -> bool {
        self.wanted.is_some_and(|(wanted, _)| {
            self.stale || self.settled.is_none_or(|(known, ..)| known != wanted)
        })
    }

    /// What is under way, for the list of what Studio is still doing.
    /// `None` when nothing is.
    pub(super) fn busy_words(&self) -> Option<&'static str> {
        let (wanted, _) = self.wanted.filter(|_| self.pending())?;
        let rendering = match &self.task {
            Some(task) => task.rendering.load(Ordering::Relaxed),
            // The canvas is not ready for a measure: none is under way.
            None if self.stale => return None,
            None => self.kept(wanted.picture).is_none(),
        };
        Some(if rendering {
            "measuring the whole picture"
        } else {
            "comparing the patches with the whole picture's measure"
        })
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

    fn kept(&self, picture: u64) -> Option<&Kept> {
        self.kept.iter().find(|kept| kept.picture == picture)
    }

    /// Notes what the canvas resolves from samples now. The time a picture
    /// was first seen is kept while only the panes change.
    fn want(&mut self, wanted: Wanted, now: Instant) {
        let since = match self.wanted {
            Some((known, since)) if known.picture == wanted.picture => since,
            _ => now,
        };
        self.wanted = Some((wanted, since));
        self.stale = false;
    }

    /// Notes that the canvas does not show a settled picture now: a new
    /// sampling, a plane or the scenes are still being worked out. Nothing
    /// is measured or compared until [`Self::want`] is next called.
    fn decline(&mut self) {
        self.stale = true;
    }

    /// Whether a measure or a comparison may start for `asked`: only when
    /// `now`, worked out from the canvas as it is, is the same. When it is
    /// not, what is wanted is worked out again before anything starts.
    fn may_start(&mut self, asked: Wanted, now: Option<Wanted>) -> bool {
        if !self.stale && now == Some(asked) {
            return true;
        }
        self.stale = true;
        self.seen_version = None;
        false
    }

    fn next(&self, now: Instant) -> Next {
        let Some((wanted, since)) = self.wanted else {
            return Next::Nothing;
        };
        if self.stale
            || self.task.is_some()
            || self.settled.is_some_and(|(known, ..)| known == wanted)
        {
            return Next::Nothing;
        }
        if let Some(kept) = self.kept(wanted.picture) {
            return match kept
                .compared
                .iter()
                .find(|(places, _)| *places == wanted.places)
            {
                Some((_, difference)) => Next::Known(*difference, kept.exact.clone()),
                None => Next::Compare(kept.exact.clone()),
            };
        }
        // A slider being dragged starts no render of the whole picture.
        if now.saturating_duration_since(since) < SETTLE {
            return Next::Nothing;
        }
        Next::Measure
    }

    /// Keeps what a measure or a comparison for `wanted` found.
    fn keep(&mut self, wanted: Wanted, measured: &Measured) {
        let mut kept = match self
            .kept
            .iter()
            .position(|kept| kept.picture == wanted.picture)
        {
            Some(at) => self.kept.remove(at),
            None => Kept {
                picture: wanted.picture,
                exact: measured.exact.clone(),
                compared: Vec::new(),
            },
        };
        kept.exact = measured.exact.clone();
        kept.compared.retain(|(places, _)| *places != wanted.places);
        kept.compared
            .insert(0, (wanted.places, measured.difference));
        kept.compared.truncate(COMPARED);
        self.kept.insert(0, kept);
        self.kept.truncate(KEPT);
    }

    /// Records the comparison for `wanted` when the canvas still shows it
    /// and has not moved on to a picture that is not ready.
    /// Returns whether the canvas is then to draw with the whole picture's
    /// values.
    fn settle(&mut self, wanted: Wanted, difference: ResolveDifference) -> bool {
        if self.stale || self.wanted.map(|(known, _)| known) != Some(wanted) {
            return false;
        }
        let corrected = difference.needs_correction();
        self.settled = Some((wanted, difference, corrected));
        corrected
    }
}

impl Studio {
    /// Starts, follows and takes in the measure of the whole picture for
    /// what the canvas shows. Called a few times a second.
    pub(super) fn follow_exact_resolve(&mut self) {
        self.note_what_is_resolved();
        // A measure of a picture the canvas no longer shows is stopped. A
        // measure of the same picture for other panes goes on: what it
        // finds is kept, and the panes shown now are compared with it.
        let picture = self.exact.wanted.map(|(wanted, _)| wanted.picture);
        if self
            .exact
            .task
            .as_ref()
            .is_some_and(|task| Some(task.wanted.picture) != picture)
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
                    self.exact.keep(task.wanted, &measured);
                    let corrected = self.exact.settle(task.wanted, measured.difference);
                    if super::timing() {
                        eprintln!(
                            "exact: stretch differs by {:.5}, noise by {:.3}; corrected: {corrected}",
                            measured.difference.stretch, measured.difference.noise
                        );
                    }
                    if corrected {
                        self.draw_with_exact(measured.exact);
                    }
                }
                // Not measured, as when a plane could not be worked out:
                // the canvas keeps what its patches gave, and the picture
                // is measured again once it, its steps or the panes
                // change.
                Err(error) => {
                    if super::timing() {
                        eprintln!("exact: not measured: {error}");
                    }
                    self.exact.settle(task.wanted, ResolveDifference::default());
                }
            }
        }
        let Some((wanted, _)) = self.exact.wanted else {
            return;
        };
        match self.exact.next(Instant::now()) {
            Next::Nothing => {}
            Next::Known(difference, exact) => {
                if self.exact.settle(wanted, difference) {
                    self.draw_with_exact(exact);
                }
            }
            Next::Compare(known) => self.start_exact_resolve(wanted, Some(known)),
            Next::Measure => self.start_exact_resolve(wanted, None),
        }
    }

    /// Draws the canvas with the whole picture's values in `exact` from
    /// now on, unless it does already.
    fn draw_with_exact(&mut self, exact: Arc<ExactPicture>) {
        if self
            .exact
            .drawn_with
            .as_ref()
            .is_some_and(|drawn| Arc::ptr_eq(drawn, &exact))
        {
            return;
        }
        self.exact.drawn_with = Some(exact.clone());
        self.scene_worker.set_exact(Some(exact.clone()));
        self.resolved_chains.exact = Some(exact);
        let before = self.scene_version;
        self.refresh_canvas();
        // The scenes' version moved; what is resolved did not. A version
        // not looked at yet stays so, and its picture is worked out at the
        // next look.
        self.exact.seen_version = seen_after_redraw(
            self.exact.seen_version,
            before,
            self.scene_version,
        );
    }

    /// Works out what the canvas resolves from samples now, once per
    /// version of the scenes.
    fn note_what_is_resolved(&mut self) {
        if self.exact.seen_version == Some(self.scene_version) {
            return;
        }
        let Some(wanted) = self.resolved_now() else {
            if super::panes::needs_picture(&self.document) {
                // Not ready: looked at again at the next call.
                self.exact.decline();
            } else {
                self.exact.wanted = None;
                self.exact.seen_version = Some(self.scene_version);
            }
            return;
        };
        self.exact.seen_version = Some(self.scene_version);
        self.exact.want(wanted, Instant::now());
    }

    /// What the canvas resolves from samples as it is now. `None` when the
    /// document reads no samples, or the canvas is not ready to measure.
    ///
    /// The canvas must show the sampling it asked for, with every plane
    /// worked out and each band analysed from the whole image, before the
    /// picture is worth measuring.
    fn resolved_now(&self) -> Option<Wanted> {
        let id = self
            .picture_samples
            .as_ref()
            .map(|(id, _)| *id)
            .filter(|id| self.picture_wanted == Some(*id))?;
        let ready = self.store_path().is_some()
            && !self.scene_worker.busy()
            && self.derive_tasks.is_empty()
            && self.whole_samples.is_none()
            && super::panes::needs_picture(&self.document);
        ready.then(|| {
            Wanted::of(
                id,
                &format!("{:?}", self.document.picture_steps().collect::<Vec<_>>()),
                &self.places,
                self.bands_generation,
            )
        })
    }

    /// Starts a thread that measures the whole picture for the panes, or,
    /// with the picture's kept measure in `known`, compares the panes with
    /// it and measures only when it lacks what they ask for.
    ///
    /// The thread reads the document, the planes and the samples as they
    /// are now, and what it finds is kept as `wanted`'s. Nothing starts
    /// unless the canvas, as it is now, resolves `wanted`.
    fn start_exact_resolve(&mut self, wanted: Wanted, known: Option<Arc<ExactPicture>>) {
        let now = self.resolved_now();
        if !self.exact.may_start(wanted, now) {
            return;
        }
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
        let rendering = Arc::new(AtomicBool::new(known.is_none()));
        let done = Arc::new(Mutex::new(None));
        let (halt, result, renders) = (stop.clone(), done.clone(), rendering.clone());
        std::thread::Builder::new()
            .name("whole-picture measure".into())
            .spawn(move || {
                let started = Instant::now();
                let measured = measure(
                    &document,
                    &bands,
                    store,
                    &planes,
                    &resolved,
                    &places,
                    region,
                    id,
                    &samples,
                    known.as_ref(),
                    &renders,
                    halt,
                );
                if super::timing() {
                    eprintln!(
                        "exact: {} in {:.1} ms",
                        if renders.load(Ordering::Relaxed) {
                            "measured the whole picture"
                        } else {
                            "compared the panes with the kept measure"
                        },
                        started.elapsed().as_secs_f64() * 1e3
                    );
                }
                *result.lock().expect("whole-picture measure") = Some(measured);
            })
            .expect("spawning a measure");
        self.exact.task = Some(Task {
            wanted,
            stop,
            rendering,
            done,
        });
    }
}

/// The scenes' version [`ExactResolve::seen_version`] holds after the
/// canvas was drawn again with the whole picture's values, which moved the
/// version from `before` to `after` and changed nothing that is resolved.
/// Only a version already looked at is replaced: one the look declined, or
/// one that came since, is still to be looked at.
fn seen_after_redraw(seen: Option<u64>, before: u64, after: u64) -> Option<u64> {
    if seen == Some(before) {
        Some(after)
    } else {
        seen
    }
}

/// What the whole picture gives for the steps `places` draw, and how far
/// the canvas's `samples` of sampling `id` are from it.
///
/// `known` is what was measured of this picture before. When it holds
/// every resolve the places ask for, the whole picture is not rendered.
/// When it does not, the picture is rendered, `rendering` is set, and what
/// is found is added to `known`.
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
    known: Option<&Arc<ExactPicture>>,
    rendering: &AtomicBool,
    stop: Arc<AtomicBool>,
) -> Result<Measured, String> {
    // The places' scenes, built with the patches as the picture's samples.
    let build = |chains: &mut ResolvedChains| {
        for place in places {
            super::panes::scene(
                document,
                bands,
                &place.view(),
                0,
                Some((id, samples)),
                chains,
                &[],
            );
        }
    };
    // What the canvas resolved from its patches.
    let mut chains = ResolvedChains::from_resolved(resolved);
    chains.exact = None;
    build(&mut chains);
    let fast = chains.resolved_from(id);
    let (exact, here) =
        match known.and_then(|known| Some((known.clone(), known_for(known, resolved, &build)?))) {
            Some(found) => found,
            None => {
                rendering.store(true, Ordering::Relaxed);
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
                let here = resolve_from_whole_picture(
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
                let all = Arc::new(with_known(here.clone(), known.map(Arc::as_ref)));
                (all, here)
            }
        };
    let difference = resolve_difference(&fast, &here);
    Ok(Measured { exact, difference })
}

/// What the kept measure `known` gives for the scenes `build` builds, with
/// the noise measures in the order the scenes ask for them, as
/// `resolve_difference` compares them. `None` when the scenes ask for a
/// chain of output stretches or a noise measure `known` does not hold: the
/// whole picture is then measured for them.
///
/// `build` builds the scenes with the patches of sampling `known.id` as
/// the picture's samples, into the chains it is given.
fn known_for(
    known: &ExactPicture,
    resolved: &Resolved,
    build: &dyn Fn(&mut ResolvedChains),
) -> Option<ExactPicture> {
    // With the kept chains in place of the patches', each Tone step asks
    // for its noise under the steps as the whole picture resolved them,
    // which is how the kept measure lists it. The noise itself is left
    // out, so that each ask is recorded.
    let mut chains = ResolvedChains::from_resolved(resolved);
    chains.exact = Some(Arc::new(ExactPicture {
        id: known.id,
        chains: known.chains.clone(),
        noise: Vec::new(),
    }));
    build(&mut chains);
    let asked = chains.resolved_from(known.id);
    if !asked.chains.is_empty() {
        return None;
    }
    let noise = asked
        .noise
        .iter()
        .map(|(steps, _)| known.noise.iter().find(|(kept, _)| kept == steps).cloned())
        .collect::<Option<Vec<_>>>()?;
    Some(ExactPicture {
        id: known.id,
        chains: known.chains.clone(),
        noise,
    })
}

/// `new` with what `known` holds of the same picture that `new` does not.
fn with_known(mut new: ExactPicture, known: Option<&ExactPicture>) -> ExactPicture {
    let Some(known) = known.filter(|known| known.id == new.id) else {
        return new;
    };
    for (configs, plans) in &known.chains {
        if new.chains.iter().all(|(held, _)| held != configs) {
            new.chains.push((configs.clone(), plans.clone()));
        }
    }
    for (steps, noise) in &known.noise {
        if new.noise.iter().all(|(held, _)| held != steps) {
            new.noise.push((steps.clone(), *noise));
        }
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output_stretch::config_of;
    use serde_json::json;

    fn auto(target: f64) -> seiza_stretch::StretchConfig {
        config_of(&json!({
            "model": { "type": "auto-mtf", "target_median": target, "shadows_clip": -2.8 },
        }))
        .expect("a stretch Seiza knows")
    }

    /// Dim samples with some spread, red, green and blue alike.
    fn dim() -> Vec<f32> {
        (0..3_000)
            .map(|index| 0.02 + 0.01 * ((index * 7919) % 1000) as f32 / 1000.0)
            .collect()
    }

    fn measured(exact: ExactPicture, stretch: f32) -> Measured {
        Measured {
            exact: Arc::new(exact),
            difference: ResolveDifference {
                stretch,
                noise: 0.0,
            },
        }
    }

    /// Which rows the panes show is no part of what is measured.
    #[test]
    fn selecting_another_row_asks_for_no_new_measure() {
        let layer = uuid::Uuid::new_v4();
        let shown = Wanted::of(7, "steps", &[Place::Final], 1);
        let other = Wanted::of(
            7,
            "steps",
            &[Place::Layer {
                layer,
                alone: false,
            }],
            1,
        );
        assert_eq!(shown.picture, other.picture);
        assert_ne!(shown.places, other.places);
        // Another sampling, other steps and new samples of the bands are
        // each another picture to measure.
        for changed in [
            Wanted::of(8, "steps", &[Place::Final], 1),
            Wanted::of(7, "other steps", &[Place::Final], 1),
            Wanted::of(7, "steps", &[Place::Final], 2),
        ] {
            assert_ne!(shown.picture, changed.picture);
            assert_eq!(shown.places, changed.places);
        }
    }

    /// The whole picture is measured once the picture has stayed as it is.
    /// Other panes of the same picture are compared with that measure, and
    /// panes compared before need nothing at all.
    #[test]
    fn a_measured_picture_is_not_measured_again_for_other_panes() {
        let layer = uuid::Uuid::new_v4();
        let shown = Wanted::of(7, "steps", &[Place::Final], 1);
        let other = Wanted::of(
            7,
            "steps",
            &[Place::Layer {
                layer,
                alone: false,
            }],
            1,
        );
        let start = Instant::now();
        let mut exact = ExactResolve::default();
        exact.want(shown, start);
        assert!(matches!(exact.next(start), Next::Nothing));
        assert!(matches!(exact.next(start + SETTLE), Next::Measure));
        assert_eq!(exact.busy_words(), Some("measuring the whole picture"));

        let found = measured(ExactPicture::default(), 0.5);
        exact.keep(shown, &found);
        assert!(exact.settle(shown, found.difference));
        assert!(!exact.pending());
        assert_eq!(exact.busy_words(), None);
        assert!(matches!(exact.next(start + SETTLE), Next::Nothing));

        // Another row: at once, and with no render of the picture.
        exact.want(other, start + SETTLE);
        assert!(exact.pending());
        let Next::Compare(known) = exact.next(start + SETTLE) else {
            panic!("the kept measure is compared with");
        };
        assert!(Arc::ptr_eq(&known, &found.exact));
        assert_eq!(
            exact.busy_words(),
            Some("comparing the patches with the whole picture's measure")
        );
        let compared = Measured {
            exact: known,
            difference: ResolveDifference::default(),
        };
        exact.keep(other, &compared);
        assert!(!exact.settle(other, compared.difference));

        // Back to the first row, and to the second: both are known.
        exact.want(shown, start + SETTLE);
        let Next::Known(difference, known) = exact.next(start + SETTLE) else {
            panic!("these panes were compared before");
        };
        assert_eq!(difference, found.difference);
        assert!(Arc::ptr_eq(&known, &found.exact));
        assert!(exact.settle(shown, difference));
        exact.want(other, start + SETTLE);
        assert!(matches!(exact.next(start + SETTLE), Next::Known(..)));
    }

    /// A step that changes, a new sampling of the picture or new samples
    /// of the bands is measured again, after the picture has settled. A
    /// picture returned to, as after Undo, is not.
    #[test]
    fn a_changed_picture_is_measured_and_one_returned_to_is_not() {
        let first = Wanted::of(7, "steps", &[Place::Final], 1);
        let start = Instant::now();
        let mut exact = ExactResolve::default();
        exact.want(first, start);
        let found = measured(ExactPicture::default(), 0.0);
        exact.keep(first, &found);
        exact.settle(first, found.difference);

        let changed = Wanted::of(7, "other steps", &[Place::Final], 1);
        let later = start + SETTLE;
        exact.want(changed, later);
        assert!(exact.pending());
        assert!(matches!(exact.next(later), Next::Nothing));
        assert!(matches!(exact.next(later + SETTLE), Next::Measure));
        let again = measured(ExactPicture::default(), 0.5);
        exact.keep(changed, &again);
        assert!(exact.settle(changed, again.difference));

        exact.want(first, later + SETTLE);
        let Next::Known(_, known) = exact.next(later + SETTLE) else {
            panic!("the first picture's measure is kept");
        };
        assert!(Arc::ptr_eq(&known, &found.exact));
    }

    /// A measure that ends after the panes changed is kept for its own
    /// panes, and does not stand for the ones shown now.
    #[test]
    fn a_measure_for_panes_no_longer_shown_settles_nothing() {
        let layer = uuid::Uuid::new_v4();
        let asked = Wanted::of(7, "steps", &[Place::Final], 1);
        let shown = Wanted::of(
            7,
            "steps",
            &[Place::Layer {
                layer,
                alone: false,
            }],
            1,
        );
        let start = Instant::now();
        let mut exact = ExactResolve::default();
        exact.want(asked, start);
        exact.want(shown, start);
        let found = measured(ExactPicture::default(), 0.5);
        exact.keep(asked, &found);
        assert!(!exact.settle(asked, found.difference));
        assert!(exact.pending());
        assert!(matches!(exact.next(start), Next::Compare(_)));
    }

    /// A picture changed within the settling time, with the canvas not
    /// ready for the new one: the picture seen before is not measured, as
    /// a measure started now would read the new picture and be kept as
    /// the old one's.
    #[test]
    fn nothing_is_measured_while_the_canvas_is_not_ready() {
        let first = Wanted::of(7, "steps", &[Place::Final], 1);
        let start = Instant::now();
        let mut exact = ExactResolve::default();
        exact.want(first, start);
        // The document changed and a new sampling is under way.
        exact.decline();
        assert!(exact.pending());
        assert_eq!(exact.busy_words(), None);
        assert!(matches!(exact.next(start + SETTLE), Next::Nothing));
        assert!(matches!(exact.next(start + SETTLE * 4), Next::Nothing));
        // A measure of the first picture that ends now is kept, and does
        // not change what the canvas draws with.
        let found = measured(ExactPicture::default(), 0.5);
        exact.keep(first, &found);
        assert!(!exact.settle(first, found.difference));

        // The new picture is ready: it is measured after its own wait.
        let second = Wanted::of(8, "steps", &[Place::Final], 1);
        let ready = start + SETTLE * 4;
        exact.want(second, ready);
        assert!(matches!(exact.next(ready), Next::Nothing));
        assert!(matches!(exact.next(ready + SETTLE), Next::Measure));

        // With a kept measure of the first picture, no comparison starts
        // while the canvas is not ready either.
        exact.want(first, ready);
        exact.decline();
        assert!(matches!(exact.next(ready + SETTLE), Next::Nothing));
    }

    /// A measure is kept under the picture it read. When the canvas shows
    /// another picture by the time the measure is to start, nothing starts,
    /// and the picture shown now is the one measured.
    #[test]
    fn a_measure_starts_only_for_the_picture_the_canvas_shows() {
        let first = Wanted::of(7, "steps", &[Place::Final], 1);
        let second = Wanted::of(8, "steps", &[Place::Final], 1);
        let start = Instant::now();
        let mut exact = ExactResolve::default();
        exact.want(first, start);
        assert!(matches!(exact.next(start + SETTLE), Next::Measure));
        // The second picture's samples arrived since.
        assert!(!exact.may_start(first, Some(second)));
        assert!(exact.seen_version.is_none());
        assert!(matches!(exact.next(start + SETTLE), Next::Nothing));
        assert!(exact.kept(first.picture).is_none());
        // The canvas not ready at all starts nothing either.
        exact.want(first, start);
        assert!(!exact.may_start(first, None));
        assert!(matches!(exact.next(start + SETTLE), Next::Nothing));

        exact.want(second, start + SETTLE);
        assert!(matches!(exact.next(start + SETTLE * 2), Next::Measure));
        assert!(exact.may_start(second, Some(second)));
    }

    /// Drawing with the whole picture's values marks the new version as
    /// looked at only when the version before was.
    #[test]
    fn a_redraw_does_not_mark_an_unseen_version_as_seen() {
        assert_eq!(seen_after_redraw(Some(4), 4, 5), Some(5));
        // The look at version 4 declined: it stays to be looked at.
        assert_eq!(seen_after_redraw(Some(3), 4, 5), Some(3));
        assert_eq!(seen_after_redraw(None, 4, 5), None);
    }

    /// Only the last few pictures' measures are kept.
    #[test]
    fn the_oldest_measure_is_dropped() {
        let mut exact = ExactResolve::default();
        for id in 0..=KEPT as u64 {
            let wanted = Wanted::of(id, "steps", &[Place::Final], 1);
            exact.keep(wanted, &measured(ExactPicture::default(), 0.0));
        }
        assert_eq!(exact.kept.len(), KEPT);
        let first = Wanted::of(0, "steps", &[Place::Final], 1);
        assert!(exact.kept(first.picture).is_none());
        let last = Wanted::of(KEPT as u64, "steps", &[Place::Final], 1);
        assert!(exact.kept(last.picture).is_some());
    }

    /// A kept measure stands for panes that ask for what it holds, and
    /// not for panes that ask for another chain or another noise measure.
    #[test]
    fn a_kept_measure_covers_only_the_resolves_it_holds() {
        let samples = dim();
        let (first, second) = (auto(0.25), auto(0.1));
        let plans = |config: &seiza_stretch::StretchConfig| {
            vec![Ok(config.resolve_for(&samples, 3).unwrap())]
        };
        let known = ExactPicture {
            id: 7,
            chains: vec![(vec![first.clone()], plans(&first))],
            noise: vec![("[]".to_string(), 0.25)],
        };
        let resolved = Resolved::default();
        // The same chain, and the noise after the same steps.
        let here = known_for(&known, &resolved, &|chains| {
            chains.resolve(std::slice::from_ref(&first), Some((7, &samples)));
            chains.noise(7, &[], || 0.5);
        })
        .expect("the measure holds both");
        assert_eq!(here.noise, [("[]".to_string(), 0.25)]);
        assert_eq!(here.chains.len(), 1);
        // A chain the measure does not hold.
        assert!(known_for(&known, &resolved, &|chains| {
            chains.resolve(std::slice::from_ref(&second), Some((7, &samples)));
        })
        .is_none());
        // A noise measure it does not hold.
        let without = ExactPicture {
            noise: Vec::new(),
            ..known.clone()
        };
        assert!(known_for(&without, &resolved, &|chains| {
            chains.noise(7, &[], || 0.5);
        })
        .is_none());
        // Panes that read no samples ask for nothing.
        assert!(known_for(&without, &resolved, &|_| {}).is_some());
    }

    /// What a later measure of the same picture finds is added to what
    /// was measured before.
    #[test]
    fn a_later_measure_adds_to_the_kept_one() {
        let samples = dim();
        let (first, second) = (auto(0.25), auto(0.1));
        let plans = |config: &seiza_stretch::StretchConfig| {
            vec![Ok(config.resolve_for(&samples, 3).unwrap())]
        };
        let known = ExactPicture {
            id: 7,
            chains: vec![(vec![first.clone()], plans(&first))],
            noise: vec![("[]".to_string(), 0.25)],
        };
        let new = ExactPicture {
            id: 7,
            chains: vec![(vec![second.clone()], plans(&second))],
            noise: vec![("[]".to_string(), 0.3)],
        };
        let all = with_known(new.clone(), Some(&known));
        assert_eq!(all.chains.len(), 2);
        assert_eq!(all.chains[0].0, [second]);
        assert_eq!(all.chains[1].0, [first]);
        // The newer measure of the same steps stands.
        assert_eq!(all.noise, [("[]".to_string(), 0.3)]);
        // A measure of another sampling is not mixed in.
        let other = ExactPicture { id: 8, ..known };
        assert_eq!(with_known(new, Some(&other)).chains.len(), 1);
    }
}
