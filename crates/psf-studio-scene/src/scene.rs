//! A document as the scene the canvas draws and an export renders.
//!
//! [`scene`] turns a document, the bands of its store and a view into a
//! [`Scene`]: the layers, masks, heals and steps Seiza's compositor draws,
//! with what cannot be drawn listed by name. [`Scene::picture`] is the Seiza
//! picture of a scene once each band's stretch analysis is in it.
//!
//! What a row is, what a pane shows and how a view is planned are decided in
//! `psf-studio-core`'s `studio/place.rs`. This file turns a place into what
//! is drawn, and has the settings of the steps a person adds.

use crate::canvas::{Adjustment, ComputedMask, Layer, Mark, MaskBand, SceneParts};
use crate::derived::{DerivedKey, DerivedKind};
use crate::image_steps::Accepts;
use crate::math_range::StepAt;
use crate::output_stretch::needs_image;
use crate::store_tiles::{BandState, BandStretch, Bands, Stretch};
use crate::studio_model::InputName;
use crate::studio_model::{
    band_layer, document_from_color_setup, flow_operations, plan, BlendMode, ChannelPlan, Document,
    LayerRecord, LayerSource, MaskRecord, MaskShape, Place, PlannedStretch, StackEntry, StageKind,
    StepKind, StepRecord, Stroke, Subject, UpTo, View,
};
use crate::{
    color_steps, detail_steps, multiscale_step, output_stretch, tone_curve_step, tone_step,
};
use seiza_compose::picture::{
    Blend, FinishKind, FinishStep, LayerHeal, MaskPart, Picture, Segment, Transfer,
};
use seiza_stretch::StretchModel;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

/// How many patches a sampling of the picture reads: an eight by eight grid.
pub const PICTURE_PATCHES: usize = 64;

/// Patches of the combined picture sampled for its stretch: an eight by
/// eight grid of squares spread across `rect`, as each input is sampled.
pub fn picture_patches(rect: [f32; 4]) -> (Vec<[u32; 2]>, u32) {
    let [left, top, right, bottom] = rect.map(|value| value.max(0.0) as u32);
    let (width, height) = (right.saturating_sub(left), bottom.saturating_sub(top));
    let size = 128.min(width).min(height).max(1);
    let mut patches = Vec::with_capacity(PICTURE_PATCHES);
    for row in 0..8 {
        for column in 0..8 {
            patches.push([
                left + (width.saturating_sub(size)) * column / 7,
                top + (height.saturating_sub(size)) * row / 7,
            ]);
        }
    }
    (patches, size)
}

/// What the document asks the canvas to draw: the Combine stage's layers and
/// the Finish stage's steps with their masks.
#[derive(Default)]
pub struct Scene {
    pub layers: Vec<Layer>,
    /// The document band each stretch is of, in order: one per layer that
    /// shows a band, then the ones only computed masks read.
    pub layer_bands: Vec<usize>,
    /// The stretches, in the same order. None is the view stretch.
    pub layer_stretches: Vec<Vec<crate::store_tiles::Stretch>>,
    pub finish: Vec<FinishStep>,
    /// How many of `finish`, from the first, are steps at the top of the
    /// stack drawn as Finish steps: part of the combined picture.
    pub stacked_finish: usize,
    /// What each layer marked as a step does: a Finish step that changes
    /// only the layers beneath it.
    pub steps: Vec<seiza_compose::picture::FinishKind>,
    /// The narrowband balance: each band matched to H-alpha, with the
    /// background and midtone of its curve.
    pub balance: Vec<(usize, f32, f32)>,
    /// Heals of single layers and inputs.
    pub heals: Vec<LayerHeal>,
    /// The masks computed from inputs that the layers refer to.
    pub computed: Vec<ComputedMask>,
    /// The inputs each Pixel math step reads: the step, as it is among
    /// `steps` or `finish` with reads that stand in for them, and the band
    /// and stretch of each input it names, in the order of its reads. An
    /// input the view does not have is `None`, and reads as 0.
    pub math: Vec<(
        Arc<seiza_compose::pixel_math::PixelMath>,
        Vec<Option<MaskBand>>,
    )>,
    pub masks: Vec<Vec<MaskPart>>,
    /// The tile channels drawn together, a list for each color the layers
    /// make: a layer of one of them is drawn only where every channel in
    /// the list has a sample ([`Bands::drawn_together`]).
    pub together: Vec<Vec<usize>>,
    /// What the canvas cannot draw of the document, by name.
    pub omitted: Vec<String>,
    /// Each band's stretch analysis, at the background strength this scene
    /// draws the band with.
    pub stretches: Arc<Vec<BandStretch>>,
    /// Different for every scene, so the renderer uploads masks once.
    pub version: u64,
    /// The picture's headroom above SDR white, in stops: 0 for SDR.
    pub headroom: f32,
    /// Where each stretch continues into the headroom, as its output.
    pub knee: f32,
    /// The ranges measured for this scene's bands: see
    /// [`crate::math_range`]. A Pixel math step that rescales its result
    /// takes its range from here, and is drawn as computed until it is
    /// measured.
    pub ranges: crate::math_range::Ranges,
    /// What each band is drawn from, for [`Self::range_key`].
    pub states_key: u64,
    /// The knee of the roll-off the finished picture ends with, as a share
    /// of its peak. `None` leaves values above the peak to be clipped.
    pub roll_off: Option<f32>,
    /// The planes worked out from the store, and their tile channels.
    pub planes: Arc<Vec<(crate::derived::DerivedKey, usize)>>,
    /// Planes worked out from the whole image that the layers read, such as
    /// reduced stars, that are not done yet. The layers draw without them
    /// until they are.
    pub wanted_planes: Vec<crate::derived::DerivedKey>,
    /// Planes worked out from the whole image that the layers looked for
    /// and the canvas has, whether or not the picture draws them: a tool's
    /// result may have taken the place of the layers that read them.
    pub found_planes: Vec<crate::derived::DerivedKey>,
    /// The pane's place the scene was built for, so its label says what
    /// the pane draws while a newer scene is built.
    pub place: Option<crate::studio_model::Place>,
}

/// The planes worked out from the whole image that a scene uses
/// ([`Scene::plane_use`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaneUse {
    /// Those its stretches read that are not done yet
    /// ([`Scene::missing_planes`]).
    pub missing: Vec<DerivedKey>,
    /// Those it keeps ([`Scene::planes_read`]).
    pub read: Vec<DerivedKey>,
}

impl Scene {
    /// The scene's stretches as Seiza transfers, in order, with `nudges`
    /// added to each band's background target. A stretch whose band has
    /// no analysis yet draws nothing.
    pub fn transfers(&self, nudges: &[f64]) -> Vec<Transfer> {
        self.transfers_missing(nudges, &mut Vec::new())
    }

    /// The planes worked out from the whole image that the scene's
    /// stretches read and that are not done yet.
    pub fn missing_planes(&self) -> Vec<crate::derived::DerivedKey> {
        let mut missing = self.wanted_planes.clone();
        self.transfers_missing(&[], &mut missing);
        missing
    }

    /// The planes worked out from the whole image that the scene keeps:
    /// those its picture reads, those its layers looked for and found, and
    /// those it waits for. A plane the layers found stays while a tool's
    /// result is drawn in their place, because the scene would ask for the
    /// plane again if it were dropped, and the tool's next run renders its
    /// image from it.
    pub fn planes_read(&self) -> Vec<crate::derived::DerivedKey> {
        self.plane_use().read
    }

    /// [`Self::missing_planes`] and [`Self::planes_read`] together. Each
    /// resolves every band's stretch, which is slow on a large picture;
    /// this resolves them once.
    pub fn plane_use(&self) -> PlaneUse {
        let mut missing = self.wanted_planes.clone();
        let transfers = self.transfers_missing(&[], &mut missing);
        let inputs = self.picture_of(&transfers).inputs();
        let mut read: Vec<_> = self
            .planes
            .iter()
            .filter(|(_, channel)| inputs.contains(channel))
            .map(|(key, _)| key.clone())
            .collect();
        for key in &self.found_planes {
            if !read.contains(key) {
                read.push(key.clone());
            }
        }
        read.extend(missing.iter().cloned());
        PlaneUse { missing, read }
    }

    /// Adds to what the scene leaves out each stretch Seiza refuses with
    /// the scene's analysis, such as one whose settings contradict each
    /// other: the band is drawn without that stretch, and the pane's label
    /// says so. `names` is each band's channel, named in the note as
    /// `document` names it.
    pub fn note_refused_stretches(&mut self, document: &Document, names: &[String]) {
        let hdr = (f64::from(self.headroom), f64::from(self.knee));
        let mut notes: Vec<String> = Vec::new();
        for (row, stages) in self.layer_bands.iter().zip(&self.layer_stretches) {
            let Some(stretch) = self.stretches.get(*row).filter(|_| *row < DISPLAY_FLOOR) else {
                continue;
            };
            let mut refused = Vec::new();
            stretch.transfer_noting(stages, 0.0, hdr, &|_| None, &mut Vec::new(), &mut refused);
            let label = names
                .get(*row)
                .map_or_else(|| "a band".to_string(), |name| document.input_label(name));
            let failed = stretch
                .highlights_failure()
                .map(|error| format!("the highlights of {label} at full resolution ({error})"));
            let refused = refused
                .into_iter()
                .map(|reason| format!("stretch of {label} ({reason})"));
            for note in refused.chain(failed) {
                if !notes.contains(&note) && !self.omitted.contains(&note) {
                    notes.push(note);
                }
            }
        }
        self.omitted.extend(notes);
    }

    fn transfers_missing(
        &self,
        nudges: &[f64],
        missing: &mut Vec<crate::derived::DerivedKey>,
    ) -> Vec<Transfer> {
        let planes = |key: &crate::derived::DerivedKey| {
            self.planes
                .iter()
                .find(|(known, _)| known == key)
                .map(|(_, channel)| *channel)
        };
        self.layer_bands
            .iter()
            .zip(&self.layer_stretches)
            .map(|(row, stages)| {
                let band = band_of_row(*row);
                // A plane the store stretched is shown as it is, and one
                // worked out with a transfer of its own takes that.
                let mut transfer = if *row >= DISPLAY_FLOOR {
                    match stages.as_slice() {
                        [Stretch::Fixed(fixed)] => fixed.clone(),
                        _ => Transfer::identity(),
                    }
                } else {
                    self.stretch_of(*row, stages, nudges, &planes, missing)
                };
                // A narrowband channel matched to H-alpha ends with its
                // balance.
                if let Some((_, background, midtone)) = self
                    .balance
                    .iter()
                    .find(|(known, _, _)| Some(*known) == band)
                {
                    transfer
                        .stages
                        .push(seiza_compose::picture::TransferStage::Balance {
                            background: *background,
                            midtone: *midtone,
                        });
                }
                transfer
            })
            .collect()
    }

    /// The transfer of row `band`'s stretch, moved by its nudge. A band
    /// with no analysis yet draws nothing.
    fn stretch_of(
        &self,
        band: usize,
        stages: &[crate::store_tiles::Stretch],
        nudges: &[f64],
        planes: &dyn Fn(&crate::derived::DerivedKey) -> Option<usize>,
        missing: &mut Vec<crate::derived::DerivedKey>,
    ) -> Transfer {
        let nudge = nudges.get(band).copied().unwrap_or(0.0);
        self.stretches.get(band).map_or_else(
            || Transfer::of([seiza_compose::picture::TransferStage::Scale(0.0)]),
            |stretch| {
                stretch.transfer(
                    stages,
                    nudge,
                    (f64::from(self.headroom), f64::from(self.knee)),
                    planes,
                    missing,
                )
            },
        )
    }

    /// The Finish steps as text, for an id of what the scene draws that
    /// counts them: [`Self::picture_id`] counts only what they act on.
    pub fn finish_words(&self) -> String {
        format!("{:?}", self.finish)
    }

    /// The scene as the Seiza picture the canvas draws, with each band's
    /// stretch moved by `nudges`.
    pub fn picture(&self, nudges: &[f64]) -> Picture {
        self.picture_of(&self.transfers(nudges))
    }

    /// [`Self::picture`] with the stretches already resolved.
    fn picture_of(&self, transfers: &[Transfer]) -> Picture {
        let mut picture = self.picture_unmeasured(transfers);
        // Each Pixel math step that rescales takes its measured range.
        let rescaling = Self::rescaling_steps(&picture);
        if !rescaling.is_empty() {
            let measured = self
                .ranges
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone();
            for at in rescaling {
                let fit = measured
                    .get(&self.range_key(at))
                    .copied()
                    .unwrap_or(crate::math_range::NOT_MEASURED);
                let kind = match at {
                    StepAt::Layer(index) => match &mut picture.layers[index].kind {
                        seiza_compose::picture::LayerKind::Step(kind) => kind,
                        _ => continue,
                    },
                    StepAt::Finish(index) => &mut picture.finish[index].kind,
                };
                if let FinishKind::PixelMath(step) = kind {
                    *step = Arc::new(seiza_compose::pixel_math::PixelMath {
                        fit: Some(fit),
                        ..(**step).clone()
                    });
                }
            }
        }
        // The roll-off is the picture's last step, after every Finish
        // step, so it is not one of `finish`, whose steps are the
        // document's. Seiza sets the peak it works up to.
        if let Some(knee) = self.roll_off {
            picture.finish.push(seiza_compose::picture::FinishStep {
                kind: seiza_compose::picture::FinishKind::RollOff(
                    seiza_compose::roll_off::RollOff {
                        knee,
                        peak: 1.0,
                        ceiling: None,
                    },
                ),
                opacity: 1.0,
                mask: None,
                range: None,
            });
        }
        picture
    }

    /// Whether the scene has a Pixel math step that rescales its result,
    /// so that [`Self::ranges_wanted`] is worth asking.
    pub fn rescales(&self) -> bool {
        self.steps
            .iter()
            .chain(self.finish.iter().map(|step| &step.kind))
            .any(|kind| matches!(kind, FinishKind::PixelMath(step) if step.fit.is_some()))
    }

    /// The Pixel math steps of `picture` that rescale their result.
    fn rescaling_steps(picture: &Picture) -> Vec<StepAt> {
        let rescales =
            |kind: &FinishKind| matches!(kind, FinishKind::PixelMath(step) if step.fit.is_some());
        let layers = picture.layers.iter().enumerate().filter_map(|(at, layer)| {
            matches!(&layer.kind, seiza_compose::picture::LayerKind::Step(kind) if rescales(kind))
                .then_some(StepAt::Layer(at))
        });
        let finish = picture
            .finish
            .iter()
            .enumerate()
            .filter_map(|(at, step)| rescales(&step.kind).then_some(StepAt::Finish(at)));
        layers.chain(finish).collect()
    }

    /// What the range of the Pixel math step `at` is kept by: everything
    /// the picture up to the step is drawn from.
    pub fn range_key(&self, at: StepAt) -> u64 {
        let (layers, finish) = match at {
            StepAt::Layer(index) => (&self.layers[..(index + 1).min(self.layers.len())], &[][..]),
            StepAt::Finish(index) => (
                &self.layers[..],
                &self.finish[..(index + 1).min(self.finish.len())],
            ),
        };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(
            &format!(
                "{at:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{}",
                layers,
                finish,
                self.steps,
                self.layer_bands,
                self.layer_stretches,
                self.computed,
                self.heals,
                self.balance,
                self.planes,
                self.math,
                self.headroom,
                self.knee,
                self.states_key,
            ),
            &mut hasher,
        );
        std::hash::Hasher::finish(&hasher)
    }

    /// The Pixel math steps whose range is not measured yet, each with the
    /// picture to measure: the scene's up to the step, with the step's
    /// result as computed ([`crate::math_range::unscaled_up_to`]).
    pub fn ranges_wanted(&self) -> Vec<(u64, Picture)> {
        let picture = self.picture_unmeasured(&self.transfers(&[]));
        let measured = self
            .ranges
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        Self::rescaling_steps(&picture)
            .into_iter()
            .filter_map(|at| {
                let key = self.range_key(at);
                (!measured.contains_key(&key))
                    .then(|| Some((key, crate::math_range::unscaled_up_to(&picture, at)?)))
                    .flatten()
            })
            .collect()
    }

    /// The scene as a Seiza picture before the ranges and the roll-off.
    fn picture_unmeasured(&self, transfers: &[Transfer]) -> Picture {
        Picture {
            headroom: self.headroom,
            ..crate::canvas::picture(
                &SceneParts {
                    layers: &self.layers,
                    computed: &self.computed,
                    masks: &self.masks,
                    heals: &self.heals,
                    finish: &self.finish,
                    steps: &self.steps,
                    math: &self.math,
                    together: &self.together,
                },
                transfers,
            )
        }
    }

    /// The combined picture, before the Finish steps: what the canvas
    /// samples for the output stretches resolved from it.
    pub fn combined(&self, nudges: &[f64]) -> Picture {
        let picture = self.picture(nudges);
        Picture {
            finish: picture
                .finish
                .iter()
                .take(self.stacked_finish)
                .cloned()
                .collect(),
            ..picture
        }
    }
}

/// The adjustments offered in the Combine stage, for one layer or for the
/// layers beneath: the name and what the canvas does.
pub const ADJUSTMENTS: [(&str, Adjustment); 5] = [
    (ADJUSTMENT_NAMES[0], Adjustment::Exposure),
    (ADJUSTMENT_NAMES[1], Adjustment::Curves),
    (ADJUSTMENT_NAMES[2], Adjustment::Saturation),
    (ADJUSTMENT_NAMES[3], Adjustment::GreenReduction),
    (ADJUSTMENT_NAMES[4], Adjustment::BlackPoint),
];

use crate::studio_model::{amount_key, ADJUSTMENT_NAMES};
/// The tables of the controls a person sets, which the core crate holds
/// for PSF Studio and for PSF Guard's web page: a label or a range is
/// written once.
pub use crate::studio_model::{
    amount_range, ghs_hdr_value, is_hdr_setting, keep_stretch_valid, stretch_settings,
    BALANCE_CONTROLS, CORE_THRESHOLD, DECONVOLUTION_SETTINGS, GHS_HEADROOM_START,
    GHS_HEADROOM_STRENGTH, MAX_SKY_FLOOR, RANGE_BRIGHTEST, RANGE_MAX_FEATHER, RANGE_TOP_POSITION,
    STRETCHES,
};

/// The adjustment that takes green down toward the brighter of red and
/// blue, as a narrowband palette's green excess is taken out.
pub const GREEN_REDUCTION: &str = flow_operations::GREEN_REDUCTION;

/// A new step of `name`, with the settings a step of that name starts
/// with: the core crate's, the one place that has them.
pub fn operation(name: &str, accepts: Accepts) -> StepRecord {
    StepRecord::new(StepKind::Operation {
        operation: name.to_string(),
        accepts,
        settings: crate::studio_model::starting_settings(name),
    })
}

/// A new Output stretch step: a generalized hyperbolic stretch of the
/// combined picture, linked across the channels. It needs no samples of the
/// picture, so the canvas draws it at once.
pub fn output_stretch_step() -> StepRecord {
    operation(flow_operations::OUTPUT_STRETCH, Accepts::Display)
}

/// A new Stretch step for the input `band` of `document`: Layered, HDR for
/// the input's first stretch, and a generalized hyperbolic stretch after
/// another stretch. The core crate chooses.
pub fn stretch_step(document: &Document, band: Option<&str>) -> StepRecord {
    let mut step = StepRecord::new(StepKind::Operation {
        operation: flow_operations::STRETCH.to_string(),
        accepts: Accepts::Linear,
        settings: document.new_stretch_settings(band),
    });
    step.band = band.map(str::to_string);
    step
}

/// PSF Guard's built-in default color setup.
const DEFAULT_COLOR_SETUP: &str = psf_studio_core::DEFAULT_COLOR_SETTINGS;

/// A new document: PSF Guard's default color flow over the store's inputs.
/// The steps and their settings are the ones PSF Guard's color previews
/// apply. The layers are the palette that uses the most of the inputs.
pub fn flow_document(inputs: &[String]) -> Document {
    let channels: Vec<&str> = inputs.iter().map(String::as_str).collect();
    let settings = serde_json::from_str(DEFAULT_COLOR_SETUP).expect("the default setup is JSON");
    let mut document = document_from_color_setup("Untitled", &settings, &channels)
        .expect("the default setup makes a document");
    // Studio starts from the Layered, HDR stretch.
    document.use_starting_stretch();
    // When no palette fits the inputs, each still gets a layer in a color
    // of its own, so nothing a store holds is left out of the first picture.
    let plain: Vec<Uuid> = document
        .layers()
        .iter()
        .filter(|layer| layer.color.is_none())
        .map(|layer| layer.id)
        .collect();
    let count = plain.len() as f32;
    for (at, id) in plain.into_iter().enumerate() {
        let layer = document.layer_mut(id).expect("the layer was just listed");
        let LayerSource::Band { band } = &layer.source else {
            continue;
        };
        let fresh = band_layer(
            band,
            360.0 * at as f32 / count,
            0.8,
            BlendMode::Add,
            seiza_compose::space::OutputSpace::Rec2020,
        );
        layer.name = fresh.name;
        layer.blend = fresh.blend;
        layer.color = fresh.color.map(|color| color.map(|part| part / count));
    }
    // Two adjustments on top that PSF Guard's flow does not have, to start
    // the picture's own edits. They stay out of PSF Guard's settings.
    for name in ["Curves", "Saturation"] {
        document.add_picture_step(operation(name, Accepts::Display));
    }
    document
}

/// `count` of a thing, and where a mask limits its layer or step: the core
/// crate's words, which PSF Guard's web page shows too.
pub use crate::studio_model::{counted, mask_words};

/// A new Deconvolution step's settings: Seiza's conservative settings at
/// the star width PSF Guard starts a stack's deconvolution with.
pub fn new_deconvolution() -> serde_json::Value {
    crate::studio_model::starting_settings(flow_operations::DECONVOLUTION)
}

/// The value a Deconvolution step has for `key`: the one it stores, or the
/// one a new step starts with. Seiza refuses a step that leaves a setting
/// out, so a slider that shows this value writes a whole step when it
/// moves. `low` is for a setting with no number.
pub fn deconvolution_value(settings: &serde_json::Value, key: &str, low: f64) -> f64 {
    crate::studio_model::step_setting(flow_operations::DECONVOLUTION, settings, key).unwrap_or(low)
}

/// An operation's amount from its settings, or the amount a step of the
/// operation runs with when it stores none: the core crate's value. 0 for
/// an operation with no amount.
pub fn amount_in(operation: &str, settings: &serde_json::Value) -> f32 {
    crate::studio_model::step_setting(operation, settings, amount_key(operation))
        .map_or(0.0, |amount| amount as f32)
}

/// The state each of the store's bands is in when its first stretch reads
/// it in the finished picture: after the input's Linear steps that are on
/// and that the store holds, a background extraction at its strength. A
/// band that is not one of the document's inputs is as stacked.
pub fn stretched_states(document: &Document, bands: &Bands) -> Vec<BandState> {
    let view = View {
        subject: Subject::Combined,
        up_to: UpTo::Final,
        stretch: Default::default(),
        own_until: None,
    };
    let mut states = vec![BandState::default(); bands.len()];
    for input in plan(document, &view).inputs {
        let Some(band) = bands.band_of(&input.channel) else {
            continue;
        };
        let reached: Vec<(Uuid, Option<f32>)> = input
            .linear
            .iter()
            .filter_map(|id| {
                let (_, step) = document.step(*id)?;
                let background = step.kind.name() == flow_operations::BACKGROUND;
                Some((*id, background.then(|| amount(step))))
            })
            .collect();
        let (mut state, _) = bands.state_after(band, &reached);
        if bands.planes(band, state).1.is_none() {
            state.background = 0.0;
        }
        state.link = stretch_link(document, &input.channel);
        states[band] = state;
    }
    states
}

pub fn amount(step: &StepRecord) -> f32 {
    match &step.kind {
        StepKind::Operation {
            operation,
            settings,
            ..
        } => amount_in(operation, settings),
        StepKind::Heal { .. } => 0.0,
    }
}

/// Settings with the operation's amount changed and the rest kept.
pub fn with_amount(
    operation: &str,
    settings: &serde_json::Value,
    amount: f32,
) -> serde_json::Value {
    let mut settings = match settings {
        serde_json::Value::Object(settings) => settings.clone(),
        _ => serde_json::Map::new(),
    };
    settings.insert(amount_key(operation).to_string(), amount.into());
    serde_json::Value::Object(settings)
}

/// The step setting that holds the sky floor of a stretch with none of its
/// own: beside the stretch's model, which Seiza reads, and which PSF Guard's
/// settings leave out.
pub const SKY_FLOOR: &str = crate::studio_model::SKY_FLOOR;

/// The sky floor a Stretch step runs with: its own, or none.
pub fn sky_floor(settings: &serde_json::Value) -> f64 {
    crate::studio_model::sky_floor(settings)
}

/// The key of a stretch step's core compression, kept beside its model.
pub const CORE_COMPRESSION: &str = crate::studio_model::CORE_COMPRESSION;

/// A stretch step's core compression, when it takes out any of the core's
/// range.
pub fn core_compression(settings: &serde_json::Value) -> Option<seiza_stretch::CoreCompression> {
    let core = crate::studio_model::core_compression(settings);
    (core.amount > 0.0).then_some(core)
}

/// The stage that takes a stretched sky up to `floor` to black and stretches
/// the range above it to reach white again: PixInsight's histogram
/// transformation with its shadows at the floor and midtones at the middle,
/// which is the layered stretches' sky floor in an SDR picture. After an HDR
/// stretch it shapes the range up to white, so the headroom keeps.
pub fn sky_floor_stage(floor: f64) -> Option<StretchModel> {
    (floor > 0.0).then(|| {
        serde_json::from_value(serde_json::json!({
            "type": "ht",
            "shadows": floor.min(MAX_SKY_FLOOR),
            "midtone": 0.5,
            "highlights": 1.0,
        }))
        .ok()
    })?
}

/// One of Seiza's stretches with the settings a new one starts with. The
/// values are the core crate's, the one place that has them.
pub fn new_stretch(kind: &str) -> serde_json::Value {
    crate::studio_model::new_stretch(kind)
}

/// The value a stretch has for `key`: the one its model stores, or the one
/// a stretch of its kind starts with, when a step from an older setup
/// stores its kind alone. `low` is for a setting with no number.
pub fn stretch_value(model: &serde_json::Value, key: &str, low: f64) -> f64 {
    crate::studio_model::stretch_setting(model, key).unwrap_or(low)
}

/// What the canvas does for an adjustment, by its name.
fn adjustment_kind(operation: &str) -> Option<Adjustment> {
    ADJUSTMENTS
        .iter()
        .find(|(name, _)| *name == operation)
        .map(|(_, kind)| *kind)
}

/// Whether an adjustment layer's step changes the picture as a Finish step
/// does, rather than as one of the canvas's adjustments: a stretch, Tone, a
/// heal or a tool.
pub fn is_step_layer(step: &StepRecord) -> bool {
    !matches!(&step.kind, StepKind::Operation { operation, .. } if adjustment_kind(operation).is_some())
}

/// Whether the canvas draws a step, or only keeps it in the document.
pub fn is_drawn(stage: StageKind, step: &StepRecord, bands: &Bands) -> bool {
    match (&step.kind, stage) {
        // A tool on a layer or the picture is drawn once it has run.
        (StepKind::Operation { .. }, StageKind::Combine | StageKind::Finish)
            if crate::studio_model::is_tool_step(step) =>
        {
            tool_plane(bands, step.id, 0, false).is_some()
        }
        (StepKind::Operation { operation, .. }, StageKind::Linear) => {
            let background = operation == flow_operations::BACKGROUND;
            // The store's red, green and blue hold the calibration.
            (operation == flow_operations::COLOR_CALIBRATION && bands.is_calibrated())
                // A step that changes the inputs is drawn when the store
                // holds an input after it.
                || ((background
                    || crate::studio_model::is_tool_step(step)
                    || operation == flow_operations::DECONVOLUTION
                    || operation == flow_operations::LINEAR_FIT)
                    && bands.has_step_anywhere(step.id, background))
                // A Weighted sum is drawn when the store holds the input it
                // makes.
                || (operation == flow_operations::LINE_SUM
                    && step
                        .band
                        .as_deref()
                        .is_some_and(|sum| bands.band_of(sum).is_some()))
        }
        // Every stretch of an input is drawn, the layered ones included.
        (StepKind::Operation { .. }, StageKind::Stretch) if stretch_model(step).is_some() => true,
        // The narrowband balance is drawn while it is on.
        (
            StepKind::Operation {
                operation,
                settings,
                ..
            },
            StageKind::Stretch,
        ) if operation == flow_operations::NARROWBAND => settings["balance"].is_object(),
        (StepKind::Operation { operation, .. }, StageKind::Stretch) => {
            operation == flow_operations::STRETCH
                || (operation == flow_operations::STAR_STRETCH && bands.has_stars())
                // An adjustment of one input, a group's inputs or every
                // input, after each one's stretch: one of the canvas's
                // adjustments, or a step that works on the whole image,
                // drawn as a layer's own such step is.
                || adjustment_kind(operation).is_some()
                || (crate::studio_model::is_input_adjustment(StageKind::Stretch, step)
                    && is_drawn(StageKind::Finish, step, bands))
        }
        // A layer's or a group's own step: one of the canvas's
        // adjustments, or a step that works on the whole image, such as
        // White balance or Tone, drawn over the layer or the group alone.
        (StepKind::Operation { operation, .. }, StageKind::Combine) => {
            adjustment_kind(operation).is_some() || is_drawn(StageKind::Finish, step, bands)
        }
        // A heal of one input, of one layer, or of the whole picture.
        (StepKind::Heal { .. }, StageKind::Linear) => step.band.is_some(),
        (StepKind::Heal { .. }, StageKind::Combine | StageKind::Finish) => true,
        (
            StepKind::Operation {
                operation,
                settings,
                ..
            },
            StageKind::Finish,
        ) => {
            operation == "Curves"
                || operation == "Saturation"
                || operation == tone_step::OPERATION
                || color_steps::is_color_step(operation)
                || multiscale_step::is_multiscale(operation)
                || detail_steps::is_detail_step(operation)
                || operation == tone_curve_step::OPERATION
                || operation == crate::studio_model::step_operations::PIXEL_MATH
                // The layered stretch needs the whole image.
                || (operation == flow_operations::OUTPUT_STRETCH
                    && output_stretch::config_of(settings)
                        .is_some_and(|config| !needs_image(&config.model)))
        }
        // No step of the Sources or the Export stage is drawn, and a heal
        // is no step of the Stretch stage.
        (
            StepKind::Operation { .. } | StepKind::Heal { .. },
            StageKind::Sources | StageKind::Export,
        )
        | (StepKind::Heal { .. }, StageKind::Stretch) => false,
    }
}

/// The band of a stretch table row that leaves samples as they are: the row
/// of planes worked out already stretched, such as a tool's result.
pub const DISPLAY_ROW: usize = usize::MAX;

/// Rows from here up leave samples as they are.
pub const DISPLAY_FLOOR: usize = DISPLAY_ROW - 65_536;

/// The row of a band whose plane the store holds stretched for display: it
/// leaves samples as they are, and still names the band.
pub fn display_row_of(band: usize) -> usize {
    DISPLAY_ROW - 1 - band.min(65_534)
}

/// The band a stretch table row draws, a band the store stretched among
/// them; `None` for a plane worked out already stretched.
pub fn band_of_row(row: usize) -> Option<usize> {
    match row {
        DISPLAY_ROW => None,
        row if row >= DISPLAY_FLOOR => Some(DISPLAY_ROW - 1 - row),
        row => Some(row),
    }
}

/// A stroke's path as the segments the canvas draws.
pub fn segments(stroke: &Stroke) -> Vec<Segment> {
    stroke.segments()
}

/// The tile channel of one channel of what a late tool step made, when the
/// canvas has it: its result, or the stars it took out.
fn tool_plane(bands: &Bands, step: Uuid, channel: u8, stars: bool) -> Option<usize> {
    bands
        .derived_planes()
        .into_iter()
        .find(|(key, _)| {
            key.kind
                == DerivedKind::Tool {
                    step,
                    channel,
                    stars,
                }
        })
        .map(|(_, plane)| plane)
}

/// How an entry of a scene's left-out list ends when it is a tool step
/// whose result the canvas does not have. A pane's label lists those apart,
/// as tools to run.
pub const NOT_RUN: &str = " (not run)";

/// How the left-out entry of an output stretch ends while it waits for the
/// layers beneath it to be sampled.
pub const SAMPLING_BENEATH: &str = "(sampling the layers beneath)";

/// The words for a tool step whose result the canvas does not have: the
/// tool, and the layer it runs on when it is one layer's own step.
fn not_run(step: &StepRecord, on: Option<&str>) -> String {
    match on {
        Some(on) => format!("{} on {on}{NOT_RUN}", step.kind.name()),
        None => format!("{}{NOT_RUN}", step.kind.name()),
    }
}

/// The words for a layer whose file the canvas does not have.
fn file_not_there(layer: &LayerRecord, file: &crate::studio_model::LayerFile) -> String {
    format!("{} ({})", layer.name, file.name)
}

/// A part of a picture that is left out only until it arrives: its absence
/// is not recorded in the document or in the store, so the same document
/// and store draw another picture once it is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Awaited {
    /// A tool step after the Linear stage whose result is not there: the
    /// tool, with the layer it runs on when it is one layer's own step.
    ToolResult(String),
    /// A layer whose file is not on this computer, or could not be read:
    /// the layer, with its file's name.
    File(String),
}

impl std::fmt::Display for Awaited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Awaited::ToolResult(tool) => write!(f, "the result of {tool}, which has not run"),
            Awaited::File(layer) => write!(f, "the file of the layer {layer}"),
        }
    }
}

/// The entries of a scene's left-out list, `omitted`, that are awaited: a
/// tool after the Linear stage whose result the scene does not have, and a
/// layer whose file it does not have.
///
/// Every other entry is the same for the same document and store: a
/// stretch Seiza refuses, a step this build does not draw, or a Linear
/// tool the store was prepared without, which the store's key records. A
/// step or a layer that is turned off is in no scene and is not listed.
pub fn awaited(document: &Document, omitted: &[String]) -> Vec<Awaited> {
    let mut known: Vec<(String, Awaited)> = Vec::new();
    let mut tool = |step: &StepRecord, on: Option<&str>| {
        let words = not_run(step, on);
        let named = words.trim_end_matches(NOT_RUN).to_string();
        known.push((words, Awaited::ToolResult(named)));
    };
    for layer in document.layers() {
        for step in &layer.steps {
            if crate::studio_model::is_tool_step(step) {
                tool(step, Some(&layer.name));
            }
        }
        if let Some(step) = layer.source.adjustment_step()
            && crate::studio_model::is_tool_step(step)
        {
            tool(step, None);
        }
    }
    for layer in document.layers() {
        if let LayerSource::File { file } = &layer.source {
            let words = file_not_there(layer, file);
            known.push((words.clone(), Awaited::File(words)));
        }
    }
    let mut found = Vec::new();
    for words in omitted {
        if let Some((_, awaited)) = known.iter().find(|(known, _)| known == words)
            && !found.contains(awaited)
        {
            found.push(awaited.clone());
        }
    }
    found
}

/// A pane label's lines for what its scene leaves out: the tools to run,
/// what else is not drawn, and what only an export draws. `omitted` is the
/// scene's list, and `gpu_left_out` how many parts the GPU could not draw.
pub fn left_out_lines(omitted: &[String], gpu_left_out: usize) -> Vec<String> {
    let (to_run, not_drawn): (Vec<&str>, Vec<&str>) = omitted
        .iter()
        .map(String::as_str)
        .partition(|words| words.ends_with(NOT_RUN));
    let to_run: Vec<&str> = to_run
        .into_iter()
        .map(|words| words.trim_end_matches(NOT_RUN))
        .collect();
    let mut lines = Vec::new();
    if !to_run.is_empty() {
        lines.push(format!("To run: {}", to_run.join(", ")));
    }
    if !not_drawn.is_empty() {
        lines.push(format!("Not drawn: {}", not_drawn.join(", ")));
    }
    match gpu_left_out {
        0 => {}
        1 => lines.push("1 part only in exports".to_string()),
        parts => lines.push(format!("{parts} parts only in exports")),
    }
    lines
}

/// What a scene's narrowband balance is resolved from: the balance's
/// settings from the document's Narrowband step, and H-alpha's, OIII's and
/// SII's bands and their rows among the scene's stretches.
pub struct BalanceSource {
    /// Changes when anything the balance is resolved from does.
    pub id: u64,
    pub options: seiza_compose::NarrowbandBalanceOptions,
    /// H-alpha, OIII and SII: each one's band, and its row in the scene.
    pub channels: Vec<(usize, usize)>,
}

/// What `scene`'s narrowband balance is resolved from. `None` when the
/// document balances nothing, or the scene draws no H-alpha and OIII.
pub fn balance_source(
    document: &Document,
    bands: &Bands,
    layer_bands: &[usize],
    layer_stretches: &[Vec<Stretch>],
    states: &[BandState],
) -> Option<BalanceSource> {
    let step = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .find(|step| step.enabled && step.kind.name() == flow_operations::NARROWBAND)?;
    let StepKind::Operation { settings, .. } = &step.kind else {
        return None;
    };
    let balance = settings.get("balance").filter(|value| !value.is_null())?;
    let mut options: seiza_compose::NarrowbandBalanceOptions =
        serde_json::from_value(balance.clone()).ok()?;
    let channels: Vec<(usize, usize)> = ["ha", "oiii", "sii"]
        .iter()
        .filter_map(|name| {
            let band = bands.band_of(name)?;
            let row = layer_bands
                .iter()
                .position(|known| band_of_row(*known) == Some(band))?;
            Some((band, row))
        })
        .collect();
    // H-alpha first, then OIII.
    let names: Vec<&str> = channels
        .iter()
        .filter_map(|(band, _)| bands.names.get(*band).map(String::as_str))
        .collect();
    if names.first() != Some(&"ha") || names.get(1) != Some(&"oiii") {
        return None;
    }
    options.has_sii = names.len() == 3;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(
        &format!(
            "{options:?}{:?}{:?}",
            channels
                .iter()
                .map(|(band, row)| (band, &layer_stretches[*row], states.get(*band)))
                .collect::<Vec<_>>(),
            bands.names
        ),
        &mut hasher,
    );
    Some(BalanceSource {
        id: std::hash::Hasher::finish(&hasher),
        options,
        channels,
    })
}

/// The output stretches that change only a part of the picture, by their
/// steps' ids, so each is resolved from samples of that part and not of
/// the picture. They are the stretches of adjustment layers that have
/// other layers above them, which change what is beneath them, and the
/// stretches among a layer's or a group's own steps, which change that
/// layer or that group's members. A stretch of an adjustment layer with
/// only other steps on the picture above it is on top.
pub fn stretches_sampled_beneath(document: &Document) -> std::collections::HashSet<Uuid> {
    let layers = document.layers();
    let mut found = std::collections::HashSet::new();
    let mut above_only_steps = true;
    for layer in layers.iter().rev() {
        let step = layer.source.adjustment_step();
        let on_picture = layer.group.is_none() && step.is_some_and(is_step_layer);
        if !layer.visible {
            continue;
        }
        found.extend(own_output_stretches(layer).map(|step| step.id));
        if let Some(step) = step
            && output_stretch_config(step).is_some()
            && (!above_only_steps || layer.group.is_some())
        {
            found.insert(step.id);
        }
        if !on_picture {
            above_only_steps = false;
        }
    }
    found
}

/// The output stretches among a layer's own steps that are on, in order.
pub fn own_output_stretches(layer: &LayerRecord) -> impl Iterator<Item = &StepRecord> {
    layer
        .steps
        .iter()
        .filter(|step| step.enabled && output_stretch_config(step).is_some())
}

/// The steps of the adjustment layers on top of the stack, by their ids: the
/// shown layers outside any group, above which only such layers lie, that
/// change the picture as a Finish step does.
fn steps_on_top(document: &Document) -> std::collections::HashSet<Uuid> {
    document
        .layers()
        .iter()
        .rev()
        .filter(|layer| layer.visible)
        .map_while(|layer| {
            layer
                .source
                .adjustment_step()
                .filter(|step| layer.group.is_none() && is_step_layer(step))
        })
        .map(|step| step.id)
        .collect()
}

/// Whether a step is Tone with Texture, which measures the picture's noise.
fn has_texture(step: &StepRecord) -> bool {
    matches!(&step.kind, StepKind::Operation { operation, settings, .. }
        if operation == tone_step::OPERATION && tone_step::from_settings(settings).texture != 0.0)
}

/// An output stretch step's settings, when it is one.
fn output_stretch_config(step: &StepRecord) -> Option<seiza_stretch::StretchConfig> {
    match &step.kind {
        StepKind::Operation {
            operation,
            settings,
            ..
        } if operation == flow_operations::OUTPUT_STRETCH => output_stretch::config_of(settings),
        _ => None,
    }
}

/// What a picture lists for an Output stretch that is a layered stretch. A
/// layered stretch reads maps of one input as stacked, so it is drawn only
/// as an input's Stretch step, and neither the canvas nor a render draws
/// it on the combined picture.
pub const LAYERED_OUTPUT_STRETCH: &str =
    "output stretch (a layered stretch is drawn only as an input's Stretch step)";

/// What a Finish step reads besides itself, wherever it sits.
struct StepContext<'a> {
    bands: &'a Bands,
    /// Samples of the combined picture, with the id of their sampling.
    picture_samples: Option<(u64, &'a [f32])>,
    chains: &'a mut output_stretch::ResolvedChains,
}

/// A Pixel math step's three expressions, with a read that stands in for
/// each input they name: the scene gives each its band and stretch once
/// the layers are laid out ([`Scene::math`]). `None` when an expression
/// does not read.
fn pixel_math_step(settings: &serde_json::Value) -> Option<seiza_compose::pixel_math::PixelMath> {
    use seiza_compose::pixel_math::{Expression, PixelMath};
    let mut channels = Vec::with_capacity(3);
    for written in crate::studio_model::pixel_math_expressions(settings) {
        channels.push(Expression::parse(&written).ok()?);
    }
    let channels: [Expression; 3] = channels.try_into().ok()?;
    let mut step = PixelMath::new(channels, |_| {
        Some(seiza_compose::picture::InputRead::new(0, Transfer::of([])))
    })
    .ok()?;
    // A step that rescales is drawn as computed until its result is
    // measured over the whole picture: the scene then gives it the range.
    if crate::studio_model::pixel_math_rescales(settings) {
        step.fit = Some(crate::math_range::NOT_MEASURED);
    }
    Some(step)
}

/// What the canvas draws for a Finish step, or `None`, with the reason in
/// `omitted` when there is one. `stretches` holds the output stretches
/// resolved for the picture; `before` are the steps drawn before this one.
fn finish_kind(
    step: &StepRecord,
    stretches: &mut HashMap<Uuid, Result<seiza_stretch::StretchPlan, output_stretch::NotDrawn>>,
    context: StepContext,
    before: &[FinishStep],
    omitted: &mut Vec<String>,
) -> Option<FinishKind> {
    if output_stretch_config(step).is_some() {
        return match stretches.remove(&step.id)? {
            Ok(plan) => Some(FinishKind::Stretch(plan)),
            Err(why) => {
                omitted.push(match why {
                    output_stretch::NotDrawn::NeedsSamples => {
                        "output stretch (sampling the picture)".to_string()
                    }
                    output_stretch::NotDrawn::NeedsSamplesBeneath => {
                        format!("output stretch {SAMPLING_BENEATH}")
                    }
                    output_stretch::NotDrawn::Refused(reason) => {
                        format!("output stretch ({reason})")
                    }
                    output_stretch::NotDrawn::NeedsImage => LAYERED_OUTPUT_STRETCH.to_string(),
                });
                None
            }
        };
    }
    Some(match &step.kind {
        StepKind::Operation {
            operation,
            settings,
            ..
        } if operation == tone_step::OPERATION => {
            let mut tone = tone_step::from_settings(settings);
            // Texture leaves the picture's noise alone: measured from the
            // samples, as the steps before this one leave them.
            if tone.texture != 0.0
                && let Some((id, samples)) = context.picture_samples
            {
                tone.noise = context.chains.picture_noise(id, before, samples);
            }
            FinishKind::Tone(tone)
        }
        StepKind::Heal {
            offset,
            shift,
            matched,
            ..
        } => FinishKind::Heal {
            offset: *offset,
            shift: std::array::from_fn(|channel| shift.get(channel).copied().unwrap_or(0.0)),
            matched: heal_match(matched),
        },
        StepKind::Operation { operation, .. } if operation == "Saturation" => {
            FinishKind::Saturation(amount(step))
        }
        StepKind::Operation {
            operation,
            settings,
            ..
        } if operation == tone_curve_step::OPERATION => {
            FinishKind::ToneCurve(tone_curve_step::from_settings(settings))
        }
        StepKind::Operation {
            operation,
            settings,
            ..
        } if operation == crate::studio_model::step_operations::PIXEL_MATH => {
            match pixel_math_step(settings) {
                Some(step) => FinishKind::PixelMath(Arc::new(step)),
                None => {
                    omitted.push("Pixel math (an expression does not read)".to_string());
                    return None;
                }
            }
        }
        StepKind::Operation {
            operation,
            settings,
            ..
        } => {
            let kind = color_steps::finish_kind(operation, settings)
                .or_else(|| multiscale_step::finish_kind(operation, settings))
                .or_else(|| detail_steps::finish_kind(operation, settings))
                .or_else(|| {
                    (operation == "Curves")
                        .then(|| FinishKind::Curves(amount(step).clamp(-1.0, 1.0)))
                });
            // `is_drawn` lets through only the operations above. One it
            // lets through that none of them draws is listed, not drawn as
            // another step.
            if kind.is_none() {
                omitted.push(format!("{operation} (no Finish step draws it)"));
            }
            kind?
        }
    })
}

/// The lists of a scene that an adjustment layer adds to.
struct StackParts<'a> {
    layers: &'a mut Vec<Layer>,
    layer_bands: &'a mut Vec<usize>,
    layer_stretches: &'a mut Vec<Vec<Stretch>>,
    heals: &'a mut Vec<LayerHeal>,
    steps: &'a mut Vec<FinishKind>,
    stacked: &'a mut Vec<FinishStep>,
}

/// What an adjustment layer added to the scene.
enum Pushed {
    Nothing,
    /// One entry, at the end of the layers.
    Layer,
    /// This many entries, at the end of the layers, each limited by the
    /// adjustment layer's shared mask.
    Channels(usize),
    /// The image a tool made, in place of every layer beneath it.
    Replaced,
}

/// Adds an adjustment layer that holds a Finish step or a tool: the step
/// changes the layers beneath it. A tool's layer is drawn from the image
/// the tool made of them, once it has run.
fn push_step_layer(
    parts: &mut StackParts,
    omitted: &mut Vec<String>,
    mask_for: &mut impl FnMut(Vec<MaskPart>) -> Option<usize>,
    stretches: &mut HashMap<Uuid, Result<seiza_stretch::StretchPlan, output_stretch::NotDrawn>>,
    context: StepContext,
    layer: &LayerRecord,
    step: &StepRecord,
) -> Pushed {
    let bands = context.bands;
    if crate::studio_model::is_tool_step(step) {
        if tool_plane(bands, step.id, 0, false).is_none() {
            omitted.push(not_run(step, None));
            return Pushed::Nothing;
        }
        let mask = mask_for(layer_strokes(layer));
        // In full, at the top, the tool's image covers every layer beneath
        // it.
        let covers = layer.opacity >= 1.0 && layer.mask.is_none() && layer.group.is_none();
        if covers {
            parts.layers.clear();
            parts.layer_bands.clear();
            parts.layer_stretches.clear();
            parts.heals.clear();
            parts.steps.clear();
            parts.stacked.clear();
            push_tool_image(
                parts.layers,
                parts.layer_bands,
                parts.layer_stretches,
                bands,
                step.id,
                false,
            );
            return Pushed::Replaced;
        }
        // Otherwise, its first channel replaces what is beneath and the
        // others add to it, each at the layer's opacity within its mask:
        // the image blended over what is beneath, in a group over its
        // members beneath.
        let first = parts.layers.len();
        push_tool_image(
            parts.layers,
            parts.layer_bands,
            parts.layer_stretches,
            bands,
            step.id,
            false,
        );
        for channel in &mut parts.layers[first..] {
            channel.opacity = layer.opacity;
            channel.mask = mask;
        }
        return Pushed::Channels(parts.layers.len() - first);
    }
    if !is_drawn(StageKind::Finish, step, bands) {
        // A layered stretch of the combined picture is drawn nowhere, so
        // the picture says so.
        if output_stretch_config(step).is_some_and(|config| needs_image(&config.model)) {
            omitted.push(LAYERED_OUTPUT_STRETCH.to_string());
        }
        return Pushed::Nothing;
    }
    // Every kind of mask on a layer is drawn: painted and shared here, a
    // range mask on the entry once the stack is built.
    let before = parts.stacked.clone();
    let Some(kind) = finish_kind(step, stretches, context, &before, omitted) else {
        return Pushed::Nothing;
    };
    // A heal is limited to its stroke, then to its layer's painted mask, as
    // a clip, and its shared mask.
    let heal = matches!(step.kind, StepKind::Heal { .. });

    let (mask, clip) = if heal {
        let stroke = mask_for(step_strokes(step));
        (stroke, mask_for(layer_strokes(layer)))
    } else {
        (mask_for(layer_strokes(layer)), None)
    };
    // A heal with no stroke heals nothing.
    if heal && mask.is_none() {
        return Pushed::Nothing;
    }
    parts.stacked.push(FinishStep {
        kind: kind.clone(),
        opacity: layer.opacity,
        mask: None,
        range: None,
    });
    parts.layers.push(Layer {
        mark: Mark::Step(parts.steps.len()),
        opacity: layer.opacity,
        mask,
        clip,
        ..plain_layer()
    });
    parts.steps.push(kind);
    Pushed::Layer
}

/// Adds an own step that works on the whole image, such as Tone or white
/// balance, over what was pushed before it in its group: the step of a
/// layer, of a group of layers, or of an input wherever the input is shown.
/// It applies at its own opacity, within its own mask. `sampled` is where
/// the picture is first sampled, and whether this step reads samples.
fn push_own_step_layer(
    parts: &mut StackParts,
    omitted: &mut Vec<String>,
    mask_for: &mut impl FnMut(Vec<MaskPart>) -> Option<usize>,
    stretches: &mut HashMap<Uuid, Result<seiza_stretch::StretchPlan, output_stretch::NotDrawn>>,
    context: StepContext,
    sampled: (&mut Option<usize>, bool),
    step: &StepRecord,
) -> Pushed {
    let mut holder = LayerRecord::new(
        step.kind.name(),
        crate::studio_model::LayerSource::Adjust { step: step.clone() },
    );
    holder.opacity = step.opacity;
    holder.mask = step.mask.clone();
    let (sampled_at, reads) = sampled;
    if sampled_at.is_none() && reads {
        *sampled_at = Some(parts.steps.len());
        parts.stacked.clear();
    }
    push_step_layer(parts, omitted, mask_for, stretches, context, &holder, step)
}

/// Adds the image a tool made, channel by channel over black in the
/// working space: three channels in their primaries, or one in white.
/// Stars are screened over what is beneath them.
fn push_tool_image(
    layers: &mut Vec<Layer>,
    layer_bands: &mut Vec<usize>,
    layer_stretches: &mut Vec<Vec<Stretch>>,
    bands: &Bands,
    step: Uuid,
    stars: bool,
) {
    let channels = tool_planes(bands, step, stars);
    push_channels(layers, layer_bands, layer_stretches, &channels, stars);
}

/// The tile channels of what a late tool step made, when the canvas has
/// them: its result, or the stars it took out.
fn tool_planes(bands: &Bands, step: Uuid, stars: bool) -> Vec<usize> {
    (0..3)
        .map_while(|channel| tool_plane(bands, step, channel, stars))
        .collect()
}

/// The tile channels of the file a file layer shows, when the canvas has
/// them: red, green and blue, or one gray channel.
fn file_planes(bands: &Bands, layer: Uuid) -> Vec<usize> {
    let planes = bands.derived_planes();
    (0..3)
        .map_while(|channel| {
            planes
                .iter()
                .find(|(key, _)| key.kind == DerivedKind::File { layer, channel })
                .map(|(_, plane)| *plane)
        })
        .collect()
}

/// Adds an image held as tile channels, channel by channel over black in
/// the working space: three channels in their primaries, or one in white.
/// With `stars`, each is screened over what is beneath it.
fn push_channels(
    layers: &mut Vec<Layer>,
    layer_bands: &mut Vec<usize>,
    layer_stretches: &mut Vec<Vec<Stretch>>,
    channels: &[usize],
    stars: bool,
) {
    let primaries = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for (index, channel) in channels.iter().enumerate() {
        let color = if channels.len() == 3 {
            primaries[index]
        } else {
            [1.0; 3]
        };
        layers.push(Layer {
            band: *channel,
            color,
            working: true,
            blend: match (stars, index) {
                (true, _) => Blend::Screen,
                (false, 0) => Blend::Normal,
                (false, _) => Blend::Add,
            },
            ..plain_layer()
        });
        layer_bands.push(DISPLAY_ROW);
        layer_stretches.push(Vec::new());
    }
}

/// The planes a stars layer under the Star stretch is drawn from: see
/// [`stretched_stars_planes`].
struct StarPlanes {
    /// The stars, stretched, or before the curve when `live` has it.
    plane: usize,
    /// The stars reduced, and how far toward them the layer blends.
    reduced: Option<(usize, f32)>,
    /// The curve the canvas applies to `plane` as it draws.
    live: Option<Transfer>,
}

/// The plane of stars reduced as `key` asks, drawn in full; until it is
/// done, it is asked for in `asked` and the plane of the same stars at the
/// nearest other reduction stands in, so moving the slider does not show
/// the stars unreduced. `amount_of` gives the reduction of a known plane
/// of the same stars, or `None` for any other plane.
fn reduced_plane(
    bands: &Bands,
    key: DerivedKey,
    asked: &mut LayerPlanes,
    amount_of: impl Fn(&DerivedKey) -> Option<u32>,
) -> Option<(usize, f32)> {
    let known = bands.derived_planes();
    if let Some((_, plane)) = known.iter().find(|(known, _)| *known == key) {
        asked.note(key, true);
        return Some((*plane, 1.0));
    }
    let target = amount_of(&key).unwrap_or(0);
    asked.note(key, false);
    known
        .iter()
        .filter_map(|(known, plane)| Some((amount_of(known)?, *plane)))
        .min_by_key(|(milli, _)| milli.abs_diff(target))
        .map(|(_, plane)| (plane, 1.0))
}

/// The layer a clipped layer or group is clipped to: the nearest layer
/// beneath it, or beneath a group's members, in the same group, that is not
/// clipped and is not an adjustment.
fn clip_base(document: &Document, id: Uuid) -> Option<&LayerRecord> {
    let layers = document.layers();
    let low = *document.block_of(id)?.start();
    let group = layers.iter().find(|layer| layer.id == id)?.group;
    layers[..low]
        .iter()
        .rev()
        .filter(|other| other.group == group)
        .find(|other| !other.clipped && !other.source.is_adjustment())
}

/// A layer that shows nothing yet: what every entry of a scene starts from.
fn plain_layer() -> Layer {
    Layer {
        mark: Mark::Layer,
        clip: None,
        computed: None,
        band: 0,
        blended: None,
        color: [1.0; 3],
        opacity: 1.0,
        blend: Blend::Normal,
        curve: 0.0,
        mask: None,
        adjustment: None,
        own: false,
        working: false,
        range: None,
    }
}

fn blend_of(blend: BlendMode) -> Blend {
    match blend {
        BlendMode::Normal => Blend::Normal,
        BlendMode::Screen => Blend::Screen,
        BlendMode::Add => Blend::Add,
        BlendMode::Multiply => Blend::Multiply,
        BlendMode::Lighten => Blend::Lighten,
        BlendMode::Darken => Blend::Darken,
        BlendMode::Luminance => Blend::Luminance,
        BlendMode::SoftLight => Blend::SoftLight,
        BlendMode::Overlay => Blend::Overlay,
    }
}

/// Adds the adjustments that belong to one layer or one group, after the
/// entry they change.
fn push_own_adjustments(
    layers: &mut Vec<Layer>,
    omitted: &mut Vec<String>,
    mask_for: &mut impl FnMut(Vec<MaskPart>) -> Option<usize>,
    shared: &mut Vec<(usize, Uuid, bool, String)>,
    owner: &LayerRecord,
    applied: &[Uuid],
) {
    let steps: Vec<&StepRecord> = owner
        .steps
        .iter()
        .filter(|step| applied.contains(&step.id))
        .collect();
    push_adjustment_steps(layers, omitted, mask_for, shared, &owner.name, &steps);
}

/// The adjustments of the input `channel` after its stretch that the view
/// reaches, in order: they change the input wherever it is shown, before a
/// layer's own steps. With `canvas`, the canvas's own adjustments, such as
/// Exposure and Curves; without, the steps that work on the whole image,
/// such as Tone and the Tone curve, which are drawn as a layer's own such
/// steps are ([`push_own_step_layer`]).
fn input_adjustments<'a>(
    document: &'a Document,
    up_to: UpTo,
    channel: &str,
    canvas: bool,
) -> Vec<&'a StepRecord> {
    let listed = crate::studio_model::input_steps(document, channel);
    let last = match up_to {
        UpTo::Step(last) => listed.iter().position(|step| step.id == last),
        UpTo::StartOf(stage) if stage <= StageKind::Stretch => return Vec::new(),
        _ => None,
    };
    listed
        .iter()
        .enumerate()
        .take_while(|(at, _)| last.is_none_or(|last| *at <= last))
        .filter_map(|(_, listed)| document.step(listed.id))
        .filter(|(stage, step)| {
            *stage == StageKind::Stretch
                && step.enabled
                && crate::studio_model::is_input_adjustment(*stage, step)
                && !crate::studio_model::is_tool_step(step)
                && matches!(&step.kind, StepKind::Operation { operation, .. }
                    if adjustment_kind(operation).is_some() == canvas)
        })
        .map(|(_, step)| step)
        .collect()
}

/// Pushes `steps`, adjustments of `owner`, as own adjustments of the layer
/// pushed just before them.
fn push_adjustment_steps(
    layers: &mut Vec<Layer>,
    omitted: &mut Vec<String>,
    mask_for: &mut impl FnMut(Vec<MaskPart>) -> Option<usize>,
    shared: &mut Vec<(usize, Uuid, bool, String)>,
    owner: &str,
    steps: &[&StepRecord],
) {
    for step in steps {
        let StepKind::Operation { operation, .. } = &step.kind else {
            continue;
        };
        let Some(kind) = adjustment_kind(operation) else {
            continue;
        };
        // A shared mask is computed from its inputs.
        let behind = match &step.mask {
            Some(MaskRecord::Shared { mask, inverted }) => Some((*mask, *inverted)),
            Some(MaskRecord::Painted(_) | MaskRecord::Range { .. }) | None => None,
        };
        if !draws_step_mask(&step.mask) && behind.is_none() {
            omitted.push(format!(
                "{operation} of {} ({})",
                owner,
                mask_kind(&step.mask)
            ));
            continue;
        }
        let mask = mask_for(mask_strokes(&step.mask));
        layers.push(Layer {
            opacity: step.opacity,
            mask,
            adjustment: Some((kind, amount(step))),
            own: true,
            range: range_of(&step.mask),
            ..plain_layer()
        });
        if let Some((mask, inverted)) = behind {
            shared.push((
                layers.len() - 1,
                mask,
                inverted,
                format!("{operation} of {}", owner),
            ));
        }
    }
}

/// The stretch a Stretch step holds, as Seiza reads it. `None` when the
/// step's settings are not a stretch Seiza knows.
pub fn stretch_model(step: &StepRecord) -> Option<StretchModel> {
    let StepKind::Operation { settings, .. } = &step.kind else {
        return None;
    };
    serde_json::from_value(settings.get("model")?.clone()).ok()
}

/// What one input is drawn from in a view: its state, the tile channel
/// that holds it in that state, the channel to blend in for the background
/// correction with how much of it, and its stretches in order.
///
/// What the canvas cannot draw is recorded as left out: a Linear step the
/// store was prepared without, and a stretch the canvas does not know.
fn band_source(
    document: &Document,
    bands: &Bands,
    band: usize,
    plan: &ChannelPlan,
    view_stretch: &[StretchModel],
    omitted: &mut Vec<String>,
) -> (BandState, usize, Option<(usize, f32)>, Vec<Stretch>, bool) {
    let label = document.input_label(&plan.channel);
    // The steps the view reached that change the input, each with its
    // strength when it is a background extraction.
    let reached: Vec<(Uuid, Option<f32>)> = plan
        .linear
        .iter()
        .filter_map(|id| {
            let (_, step) = document.step(*id)?;
            let background = step.kind.name() == flow_operations::BACKGROUND;
            Some((*id, background.then(|| amount(step))))
        })
        .collect();
    let (mut state, missing) = bands.state_after(band, &reached);
    for id in missing {
        if let Some((_, step)) = document.step(id) {
            // The store does not hold the input after this step: the step
            // is new, or was moved, since the tools ran.
            omitted.push(format!("{} of {label}{NOT_RUN}", step.kind.name()));
        }
    }
    let (plane, corrected) = bands.planes(band, state);
    if corrected.is_none() {
        state.background = 0.0;
    }
    // A first stretch the document links is resolved with its partners'
    // samples. A band drawn with the view stretch is not.
    if matches!(plan.stretch, PlannedStretch::Document(_)) {
        state.link = stretch_link(document, &plan.channel);
    }
    // A band the store holds stretched for display has no stretch to draw.
    if bands.is_display(band) {
        return (
            state,
            plane,
            corrected.map(|corrected| (corrected, state.background)),
            Vec::new(),
            false,
        );
    }
    let stages = match &plan.stretch {
        // A channel nothing stretches yet is drawn with the view stretch,
        // and an output leaves it linear.
        // A view stretch of None is the band in proportion, not a curve.
        PlannedStretch::Preview if matches!(view_stretch, [StretchModel::Identity]) => {
            vec![Stretch::Unstretched]
        }
        PlannedStretch::Preview => view_stretch.iter().cloned().map(Stretch::from).collect(),
        // An Output stretch over the channel's layer stretches it.
        PlannedStretch::Linear => Vec::new(),
        PlannedStretch::Document(steps) => steps
            .iter()
            .filter_map(|id| document.step(*id))
            .enumerate()
            .flat_map(|(at, (_, step))| match stretch_model(step) {
                None => {
                    omitted.push(format!("stretch of {label} (unknown kind)"));
                    Vec::new()
                }
                // A stretch with no sky floor of its own takes one after it.
                // The first takes core compression before it: the
                // compression reads maps of the input as stacked, so it
                // has no place after a stretch.
                Some(model) => {
                    let layered = matches!(
                        model,
                        StretchModel::Layered(_) | StretchModel::LayeredHdr(_)
                    );
                    let settings = match &step.kind {
                        StepKind::Operation { settings, .. } if !layered => Some(settings),
                        _ => None,
                    };
                    let floor = settings.map(sky_floor).and_then(sky_floor_stage);
                    let core = settings.filter(|_| at == 0).and_then(core_compression);
                    core.map(Stretch::Core)
                        .into_iter()
                        .chain(std::iter::once(Stretch::Model(model)))
                        .chain(floor.map(Stretch::Model))
                        .collect::<Vec<_>>()
                }
            })
            .collect(),
    };
    (
        state,
        plane,
        corrected.map(|corrected| (corrected, state.background)),
        stages,
        false,
    )
}

/// Whether a layer's own tool can be mixed with the layer before it: the
/// two are drawn as a group, so the layer must not be as deep in groups as
/// Seiza's groups go. Seiza nests one group deeper than a document does,
/// so this holds for every layer of a document. `layers` is the scene up
/// to the layer.
fn can_mix_tool(layers: &[Layer]) -> bool {
    let open = layers.iter().fold(0_usize, |open, entry| match entry.mark {
        Mark::GroupBegin => open + 1,
        Mark::GroupEnd => open.saturating_sub(1),
        _ => open,
    });
    open < seiza_compose::picture::MAX_GROUP_DEPTH
}

/// Whether a layer's stars can be multiplied by their catalog colors: the
/// layer and the colors are each a group, so the layer must be two levels
/// short of as deep as Seiza's groups go. `layers` is the scene up to the
/// layer.
fn can_tint_stars(layers: &[Layer]) -> bool {
    let open = layers.iter().fold(0_usize, |open, entry| match entry.mark {
        Mark::GroupBegin => open + 1,
        Mark::GroupEnd => open.saturating_sub(1),
        _ => open,
    });
    open + 1 < seiza_compose::picture::MAX_GROUP_DEPTH
}

/// Whether a view of `channel` alone, up to `up_to`, applies the document's
/// Star stretch step: the step is among the channel's steps, at or before
/// the last one the view applies.
fn reaches_star_stretch(document: &Document, up_to: UpTo, channel: &str) -> bool {
    let after = |stage: StageKind, reached: StageKind| {
        let at = |kind| StageKind::ALL.iter().position(|other| *other == kind);
        at(reached) > at(stage)
    };
    match up_to {
        UpTo::Final => true,
        UpTo::EndOf(stage) => stage == StageKind::Stretch || after(StageKind::Stretch, stage),
        UpTo::StartOf(stage) => after(StageKind::Stretch, stage),
        UpTo::Step(last) => {
            let steps = crate::studio_model::input_steps(document, channel);
            let star_stretch = steps.iter().position(|listed| {
                document
                    .step(listed.id)
                    .is_some_and(|(_, step)| step.kind.name() == flow_operations::STAR_STRETCH)
            });
            let last = steps.iter().position(|listed| listed.id == last);
            matches!((star_stretch, last), (Some(star_stretch), Some(last)) if star_stretch <= last)
        }
    }
}

/// The band a band's stretch is resolved from, and the plan it is drawn
/// with: its own, or, for the stars a tool took out of an input, that
/// input's band and steps. The stretch stays the band's own plan's, which
/// is the input's unless the stars have a Stretch step of their own, so
/// that step is drawn, resolved from the input as the copy it started as
/// was.
fn stretch_source(
    bands: &Bands,
    inputs: &[ChannelPlan],
    band: usize,
    plan: &ChannelPlan,
) -> (usize, ChannelPlan) {
    plan.channel
        // A part a star removal kept apart from the stars is drawn as the
        // stars are.
        .taken_out_of()
        .or_else(|| plan.channel.line_of())
        // Stars the store holds stretched for display are drawn as they
        // are, not through their input's stretch.
        .filter(|_| !bands.is_display(band))
        .and_then(|input| {
            let like = inputs.iter().find(|other| other.channel == input)?;
            Some((
                bands.band_of(input)?,
                ChannelPlan {
                    stretch: plan.stretch.clone(),
                    ..like.clone()
                },
            ))
        })
        .unwrap_or_else(|| (band, plan.clone()))
}

/// The number of the group the document links the first stretch of `input`
/// in, from 1 ([`Document::stretch_links`]), or 0 for an input stretched on
/// its own.
fn stretch_link(document: &Document, input: &str) -> u8 {
    document
        .stretch_links()
        .iter()
        .position(|group| group.iter().any(|member| member == input))
        .map_or(0, |at| u8::try_from(at + 1).unwrap_or(0))
}

/// What a pane's label names: the place the pane draws, which is the place
/// its scene was built for, and the place a newer scene is being built for,
/// if the pane is on its way there. A pane with no scene yet names the place
/// wanted.
pub fn pane_caption(wanted: &Place, drawn: Option<Place>) -> (Place, Option<Place>) {
    match drawn {
        Some(drawn) if drawn != *wanted => (drawn, Some(wanted.clone())),
        _ => (wanted.clone(), None),
    }
}

/// Whether the document reads samples of its picture: an output stretch
/// resolved from the picture's statistics, or Texture, which measures the
/// picture's noise.
pub fn needs_picture(document: &Document) -> bool {
    let shown = document
        .layers()
        .iter()
        .filter(|layer| layer.visible)
        .filter_map(|layer| layer.source.adjustment_step());
    shown.into_iter().any(|step| {
        let StepKind::Operation {
            operation,
            settings,
            ..
        } = &step.kind
        else {
            return false;
        };
        let stretch = operation == flow_operations::OUTPUT_STRETCH
            && output_stretch::config_of(settings).is_some_and(|config| {
                output_stretch::needs_samples(&config) && !needs_image(&config.model)
            });
        let texture =
            operation == tone_step::OPERATION && tone_step::from_settings(settings).texture != 0.0;
        stretch || texture
    })
}

/// Whether `view` draws a step that reads samples of the picture: an
/// output stretch resolved from samples, or Tone with Texture. A view that
/// stops before every such step, as an input's or a mask's does, draws the
/// same pixels whether the picture was sampled or not.
pub fn view_reads_picture(document: &Document, view: &View) -> bool {
    let planned = plan(document, view);
    let in_stack = |layer: &LayerRecord| {
        planned
            .stack
            .iter()
            .any(|entry| matches!(entry, StackEntry::Adjustment { layer: id } if *id == layer.id))
    };
    document
        .layers()
        .iter()
        .filter(|layer| layer.visible && in_stack(layer))
        .filter_map(|layer| layer.source.adjustment_step())
        .any(|step| {
            has_texture(step)
                || output_stretch_config(step)
                    .is_some_and(|config| output_stretch::needs_samples(&config))
        })
}

impl Scene {
    /// What the combined picture is made of, as a number that changes when
    /// it does: the store's tiles, the samples of the bands that their
    /// stretches are analysed from (`bands_generation`), the layers with
    /// their stretches, masks and heals, the narrowband balance, the planes
    /// worked out from the whole image, the inputs' states and the crop.
    pub fn picture_id(
        &self,
        source_generation: u64,
        bands_generation: u64,
        states: &[BandState],
        crop: Option<[f32; 4]>,
    ) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&(source_generation, bands_generation), &mut hasher);
        std::hash::Hash::hash(
            &format!(
                "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
                self.math,
                self.headroom,
                self.knee,
                self.roll_off,
                self.layers,
                self.steps,
                self.layer_bands,
                self.layer_stretches,
                self.computed,
                self.heals,
                self.balance,
                self.planes,
                states,
                crop,
            ),
            &mut hasher,
        );
        // A painted mask can have many segments; their numbers are hashed
        // as they are.
        for part in self.masks.iter().flatten() {
            let numbers: Vec<f32> = match part {
                MaskPart::Stroke(Segment {
                    from,
                    to,
                    radius,
                    hardness,
                    ..
                }) => vec![0.0, from[0], from[1], to[0], to[1], *radius, *hardness],
                MaskPart::Linear(gradient) => vec![
                    1.0,
                    gradient.start[0],
                    gradient.start[1],
                    gradient.end[0],
                    gradient.end[1],
                    f32::from(gradient.easing as u8),
                ],
                MaskPart::Radial(gradient) => vec![
                    2.0,
                    gradient.center[0],
                    gradient.center[1],
                    gradient.radii[0],
                    gradient.radii[1],
                    gradient.rotation,
                    gradient.feather,
                    f32::from(u8::from(gradient.inverted)),
                    f32::from(gradient.easing as u8),
                ],
            };
            for number in numbers.into_iter().chain([part.value()]) {
                std::hash::Hash::hash(&number.to_bits(), &mut hasher);
            }
            std::hash::Hash::hash(&(part.blend() as u8), &mut hasher);
        }
        std::hash::Hasher::finish(&hasher)
    }
}

/// The tile channels the visible layers of a scene show, and those among
/// them that give the picture beneath their luminance: a layer blended as
/// Luminance, or a member of a group that is. A hidden layer shows
/// nothing, and neither do the members of a hidden group.
fn shown_and_lit(layers: &[Layer]) -> (Vec<usize>, Vec<usize>) {
    // Each channel shown so far, with whether it is lit; and where the
    // members of each open group start among them.
    let mut channels: Vec<(usize, bool)> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for layer in layers {
        let lit = layer.blend == Blend::Luminance;
        match layer.mark {
            Mark::GroupBegin => open.push(channels.len()),
            Mark::GroupEnd => {
                let Some(start) = open.pop() else {
                    continue;
                };
                if layer.opacity <= 0.0 {
                    channels.truncate(start);
                } else if lit {
                    channels[start..]
                        .iter_mut()
                        .for_each(|member| member.1 = true);
                }
            }
            Mark::Layer if layer.adjustment.is_none() && layer.opacity > 0.0 => {
                channels.push((layer.band, lit));
                channels.extend(layer.blended.map(|(band, _)| (band, lit)));
            }
            _ => {}
        }
    }
    let lit = channels
        .iter()
        .filter(|(_, lit)| *lit)
        .map(|(channel, _)| *channel)
        .collect();
    (
        channels.into_iter().map(|(channel, _)| channel).collect(),
        lit,
    )
}

/// What the document asks the canvas to draw for a view. Returns the scene,
/// without its stretch analyses, and each band's background strength in it.
/// What the canvas cannot draw is listed in the scene, and a layer whose
/// mask cannot be drawn is not drawn at all. Seiza draws a scene with more
/// than one GPU draw holds in batches, so nothing is left out for its size.
/// `picture_samples` are RGB samples of the combined picture, with the id of
/// the sampling they came from, for the output stretches Seiza resolves from
/// the picture. `chains` keeps output stretches resolved before.
/// `view_stretch` stretches a channel nothing in the view stretches yet; an
/// export gives none, so the view stretch never reaches a file.
pub fn scene(
    document: &Document,
    bands: &Bands,
    view: &View,
    version: u64,
    picture_samples: Option<(u64, &[f32])>,
    chains: &mut output_stretch::ResolvedChains,
    view_stretch: &[StretchModel],
) -> (Scene, Vec<BandState>) {
    let unmasked = without_the_mask_of_the_layer_edited(document, view);
    let (scene, states, _) = scene_sampled_at(
        unmasked.as_ref().unwrap_or(document),
        bands,
        view,
        version,
        picture_samples,
        chains,
        view_stretch,
    );
    (scene, states)
}

/// `document` with no mask on the layer or group whose own edits `view`
/// ends in, when it has one: `None` for any other view.
///
/// A mask limits where the finished layer shows. Each of the layer's own
/// edits works on all of the layer, so a view that ends at one shows all
/// of it. The samples a layer's own Output stretch is resolved from are
/// read through such a view ([`crate::render::beneath_views`]): read
/// through the mask, they would be black wherever the mask hides the
/// layer, and the stretch would be worked out from the wrong image.
fn without_the_mask_of_the_layer_edited(document: &Document, view: &View) -> Option<Document> {
    let edited = view.own_until?.layer;
    let layer = document.layers().iter().find(|layer| layer.id == edited)?;
    if layer.mask.is_none() && layer.painted_too.is_none() && !layer.clipped {
        return None;
    }
    let mut unmasked = document.clone();
    let layer = unmasked.layer_mut(edited)?;
    layer.mask = None;
    layer.painted_too = None;
    layer.clipped = false;
    Some(unmasked)
}

/// The scene of the final picture that the canvas samples for the steps on
/// top that read samples of the picture: the output stretches resolved from
/// it and Texture. The scene ends beneath the first of them, so a stretch is
/// not resolved from samples it is already in, nor from the steps above it.
pub fn sampled_scene(
    document: &Document,
    bands: &Bands,
    version: u64,
    chains: &mut output_stretch::ResolvedChains,
    view_stretch: &[StretchModel],
) -> (Scene, Vec<BandState>) {
    let (mut scene, states, sampled_at) = scene_sampled_at(
        document,
        bands,
        &Place::Final.view(),
        version,
        None,
        chains,
        view_stretch,
    );
    // A step from there up that is drawn in the stack, such as one behind a
    // shared mask, ends the sampled scene. Only steps on top lie above it.
    if let Some(at) = sampled_at
        && let Some(cut) = scene
            .layers
            .iter()
            .position(|layer| matches!(layer.mark, Mark::Step(index) if index >= at))
    {
        scene.layers.truncate(cut);
        scene.heals.retain(|heal| heal.layer < cut);
    }
    // The steps that read these samples come before the roll-off.
    scene.roll_off = None;
    (scene, states)
}

/// [`scene`], and the place in the scene's steps from which the picture's
/// samples leave the steps out.
fn scene_sampled_at(
    document: &Document,
    bands: &Bands,
    view: &View,
    version: u64,
    picture_samples: Option<(u64, &[f32])>,
    chains: &mut output_stretch::ResolvedChains,
    view_stretch: &[StretchModel],
) -> (Scene, Vec<BandState>, Option<usize>) {
    let planned = plan(document, view);
    let mut states = vec![BandState::default(); bands.len()];
    let mut layers: Vec<Layer> = Vec::new();
    let mut layer_bands = Vec::new();
    let mut layer_stretches: Vec<Vec<Stretch>> = Vec::new();
    let mut masks: Vec<Vec<MaskPart>> = Vec::new();
    let mut heals: Vec<LayerHeal> = Vec::new();
    let mut omitted: Vec<String> = Vec::new();
    // Planes worked out from the whole image that the layers look for,
    // done or not.
    let mut layer_planes = LayerPlanes::default();
    // Strokes as a place in `masks`; `None` when there are none. Seiza
    // draws a picture with more masks than one GPU draw holds in batches.
    let mut mask_for = |strokes: Vec<MaskPart>| -> Option<usize> {
        if strokes.is_empty() {
            return None;
        }
        masks.push(strokes);
        Some(masks.len() - 1)
    };
    let find = |id: &Uuid| document.layers().iter().find(|layer| layer.id == *id);
    // The mask of each layer drawn so far, for the layers clipped to it.
    let mut mask_of: HashMap<Uuid, Option<usize>> = HashMap::new();
    // The entries whose layer may have a mask computed from inputs: the
    // entry's place in `layers`, and the layer.
    let mut masked: Vec<(usize, &LayerRecord)> = Vec::new();
    // Entries behind a shared mask that is not their layer's own: an own
    // adjustment's, a pass-through group's, or that of the layer they are
    // clipped to. The entry's place, the mask, whether it is inverted, and
    // a name to report.
    let mut shared_wanted: Vec<(usize, Uuid, bool, String)> = Vec::new();
    // A channel view draws its channel alone; a blended view draws the stack.
    let entries: Vec<StackEntry> = if planned.stack.is_empty() {
        (0..planned.channels.len())
            .map(|channel| StackEntry::Band {
                layer: Uuid::nil(),
                channel,
                clip: None,
            })
            .collect()
    } else {
        planned.stack.clone()
    };
    // The output stretches drawn, resolved in the order the picture is
    // made, each from what the ones before it left.
    let stretch_steps: Vec<&StepRecord> = entries
        .iter()
        .filter_map(|entry| match entry {
            StackEntry::Adjustment { layer } => find(layer)
                .filter(|layer| layer.visible)
                .and_then(|layer| layer.source.adjustment_step()),
            _ => None,
        })
        .filter(|step| {
            is_drawn(StageKind::Finish, step, bands) && output_stretch_config(step).is_some()
        })
        .collect();
    // A stretch with other layers above it is resolved alone, from samples
    // of what is beneath it; the stretches on top, as a chain, from samples
    // of the picture.
    let beneath_others = stretches_sampled_beneath(document);
    let (mut alone, chained): (Vec<&StepRecord>, Vec<&StepRecord>) = stretch_steps
        .into_iter()
        .partition(|step| beneath_others.contains(&step.id));
    // A layer's or a group's own stretch is resolved alone too, from
    // samples of the layer or of the group's members. A hidden layer shows
    // nothing, so its stretch is not resolved.
    alone.extend(
        document
            .layers()
            .iter()
            .filter(|layer| layer.visible)
            .flat_map(own_output_stretches)
            .filter(|step| {
                planned.own_steps.contains(&step.id) && is_drawn(StageKind::Finish, step, bands)
            }),
    );
    // The picture is sampled beneath the first step on top of the stack
    // that reads the samples: the first stretch of the chain, which is
    // resolved from them. With no chain, beneath the first Tone step whose
    // Texture measures them. Each stretch of a chain is resolved from the
    // samples with only the stretches before it applied, so a chain decides
    // the place.
    let on_top_steps = steps_on_top(document);
    let reads_samples = |step: &StepRecord| {
        on_top_steps.contains(&step.id)
            && if chained.is_empty() {
                has_texture(step)
            } else {
                chained.iter().any(|chained| chained.id == step.id)
            }
    };
    let configs: Vec<_> = chained
        .iter()
        .filter_map(|step| output_stretch_config(step))
        .collect();
    let mut stretches: HashMap<Uuid, Result<_, output_stretch::NotDrawn>> = chained
        .iter()
        .map(|step| step.id)
        .zip(chains.resolve(&configs, picture_samples))
        .collect();
    for step in alone {
        let Some(config) = output_stretch_config(step) else {
            continue;
        };
        let samples = chains.beneath.get(&step.id).cloned();
        let resolved = chains
            .resolve(
                std::slice::from_ref(&config),
                samples
                    .as_ref()
                    .map(|(id, samples)| (*id, samples.as_slice())),
            )
            .pop();
        if let Some(resolved) = resolved {
            stretches.insert(
                step.id,
                resolved.map_err(|why| match why {
                    output_stretch::NotDrawn::NeedsSamples => {
                        output_stretch::NotDrawn::NeedsSamplesBeneath
                    }
                    other => other,
                }),
            );
        }
    }
    // What each layer marked as a step does.
    let mut steps: Vec<FinishKind> = Vec::new();
    // The steps in the stack since the place the picture is sampled, for
    // Texture, which measures the picture's noise as the steps before it
    // leave it.
    let mut stacked: Vec<FinishStep> = Vec::new();
    // Where the picture is sampled, as the place in `steps` of the first
    // step on top that reads the samples: the steps from there up are left
    // out of the samples.
    let mut sampled_at: Option<usize> = None;
    // The groups of layers this view draws that show a whole group of
    // inputs together, with that group's band: its adjustments set to
    // work on the inputs combined are drawn once on such a group, as the
    // group's own, and not on each input.
    let together: HashMap<Uuid, String> = entries
        .iter()
        .filter_map(|entry| match entry {
            StackEntry::GroupEnd { group } => {
                Some((*group, document.inputs_shown_together(*group)?))
            }
            _ => None,
        })
        .collect();
    // The adjustments of the group of inputs `band` that the view reaches:
    // the canvas's own, or the steps that work on the whole image.
    let of_input_group = |band: &str, canvas: bool| -> Vec<&StepRecord> {
        let first = crate::studio_model::input_group_members(band)
            .unwrap_or_default()
            .into_iter()
            .find(|member| document.channels().contains(member));
        first.map_or(Vec::new(), |first| {
            input_adjustments(document, view.up_to, &first, canvas)
                .into_iter()
                .filter(|step| step.combined && step.band.as_deref() == Some(band))
                .collect()
        })
    };
    for entry in entries {
        let name = |layer: Option<&LayerRecord>| {
            layer.map_or("a layer".to_string(), |layer| layer.name.clone())
        };
        let (at, layer, clip) = match entry {
            StackEntry::GroupBegin { .. } => {
                layers.push(Layer {
                    mark: Mark::GroupBegin,
                    ..plain_layer()
                });
                continue;
            }
            StackEntry::GroupEnd { group } => {
                // A group that is gone still has to end, so the layers
                // after it are not blended into it.
                let found = find(&group);
                let mask = found.and_then(|group| mask_for(layer_strokes(group)));
                mask_of.insert(group, mask);
                // A clipped group shows only inside the mask of the layer
                // beneath its members.
                let base = found
                    .filter(|group| group.clipped)
                    .and_then(|group| clip_base(document, group.id));
                let clip = base.and_then(|base| match mask_of.get(&base.id) {
                    Some(mask) => *mask,
                    None => mask_for(layer_strokes(base)),
                });
                if let Some(base) = base
                    && let Some(MaskRecord::Shared { mask, inverted }) = &base.mask
                {
                    shared_wanted.push((layers.len(), *mask, *inverted, name(found)));
                }
                let hidden_base = base.is_some_and(|base| !base.visible);
                // The group's own steps that work on the whole image, such
                // as white balance or Tone: each runs over what the
                // members make together, inside the group, at its own
                // opacity and within its own mask.
                let own_step_layers: Vec<&StepRecord> = found.map_or(Vec::new(), |group| {
                    group
                        .steps
                        .iter()
                        .filter(|step| {
                            planned.own_steps.contains(&step.id)
                                && matches!(step.kind, StepKind::Operation { .. })
                                && !crate::studio_model::is_tool_step(step)
                                && is_step_layer(step)
                        })
                        .collect()
                });
                // The adjustments of the group of inputs these layers show
                // come first, as an input's come before its layer's.
                let shown_together = together.get(&group);
                let inputs_step_layers =
                    shown_together.map_or(Vec::new(), |band| of_input_group(band, false));
                for step in inputs_step_layers.into_iter().chain(own_step_layers) {
                    let reads = reads_samples(step);
                    push_own_step_layer(
                        &mut StackParts {
                            layers: &mut layers,
                            layer_bands: &mut layer_bands,
                            layer_stretches: &mut layer_stretches,
                            heals: &mut heals,
                            steps: &mut steps,
                            stacked: &mut stacked,
                        },
                        &mut omitted,
                        &mut mask_for,
                        &mut stretches,
                        StepContext {
                            bands,
                            picture_samples,
                            chains,
                        },
                        (&mut sampled_at, reads),
                        step,
                    );
                }
                layers.push(Layer {
                    mark: Mark::GroupEnd,
                    clip,
                    opacity: found.map_or(1.0, |group| {
                        if group.visible && !hidden_base {
                            group.opacity
                        } else {
                            0.0
                        }
                    }),
                    blend: found.map_or(Blend::Normal, |group| blend_of(group.blend)),
                    mask,
                    ..plain_layer()
                });
                if let Some(group) = found {
                    masked.push((layers.len() - 1, group));
                }
                if let (Some(group), Some(band)) = (found, shown_together) {
                    push_adjustment_steps(
                        &mut layers,
                        &mut omitted,
                        &mut mask_for,
                        &mut shared_wanted,
                        &group.name,
                        &of_input_group(band, true),
                    );
                }
                if let Some(group) = found {
                    push_own_adjustments(
                        &mut layers,
                        &mut omitted,
                        &mut mask_for,
                        &mut shared_wanted,
                        group,
                        &planned.own_steps,
                    );
                }
                continue;
            }
            StackEntry::Made { layer, .. } => {
                let Some(made) = find(&layer) else { continue };
                // The channels the layer shows: the stars a star removal
                // took out, screened back, or the channels of a file.
                let (channels, stars) = match &made.source {
                    LayerSource::Step { step, .. } => (tool_planes(bands, *step, true), true),
                    LayerSource::File { file } => {
                        let channels = file_planes(bands, made.id);
                        if made.visible && channels.is_empty() {
                            omitted.push(file_not_there(made, file));
                        }
                        (channels, false)
                    }
                    // A layer of an input, a group or an adjustment is no
                    // image made beside the store.
                    LayerSource::Band { .. }
                    | LayerSource::Adjust { .. }
                    | LayerSource::Adjustment { .. }
                    | LayerSource::Group => continue,
                };
                if !made.visible || channels.is_empty() {
                    continue;
                }
                let mask = mask_for(layer_strokes(made));
                // Its own heals fix the stars alone, before they are
                // screened over the picture.
                let own_heals: Vec<&StepRecord> = made
                    .steps
                    .iter()
                    .filter(|own| own.enabled && matches!(own.kind, StepKind::Heal { .. }))
                    .collect();
                layers.push(Layer {
                    mark: Mark::GroupBegin,
                    ..plain_layer()
                });
                push_channels(
                    &mut layers,
                    &mut layer_bands,
                    &mut layer_stretches,
                    &channels,
                    stars,
                );
                for own in own_heals {
                    let StepKind::Heal {
                        offset,
                        shift,
                        matched,
                        ..
                    } = &own.kind
                    else {
                        continue;
                    };
                    // A heal with no stroke heals nothing.
                    if let Some(stroke) = mask_for(step_strokes(own)) {
                        layers.push(Layer {
                            mark: Mark::Step(steps.len()),
                            mask: Some(stroke),
                            ..plain_layer()
                        });
                        steps.push(FinishKind::Heal {
                            offset: *offset,
                            shift: std::array::from_fn(|channel| {
                                shift.get(channel).copied().unwrap_or(0.0)
                            }),
                            matched: heal_match(matched),
                        });
                    }
                }
                // Its own steps that work on the whole image run over the
                // layer alone, as a group's do over the group.
                if !stars {
                    for step in made.steps.iter().filter(|step| {
                        planned.own_steps.contains(&step.id)
                            && matches!(step.kind, StepKind::Operation { .. })
                            && !crate::studio_model::is_tool_step(step)
                            && is_step_layer(step)
                    }) {
                        let reads = reads_samples(step);
                        push_own_step_layer(
                            &mut StackParts {
                                layers: &mut layers,
                                layer_bands: &mut layer_bands,
                                layer_stretches: &mut layer_stretches,
                                heals: &mut heals,
                                steps: &mut steps,
                                stacked: &mut stacked,
                            },
                            &mut omitted,
                            &mut mask_for,
                            &mut stretches,
                            StepContext {
                                bands,
                                picture_samples,
                                chains,
                            },
                            (&mut sampled_at, reads),
                            step,
                        );
                    }
                }
                layers.push(Layer {
                    mark: Mark::GroupEnd,
                    opacity: made.opacity,
                    blend: blend_of(made.blend),
                    mask,
                    ..plain_layer()
                });
                masked.push((layers.len() - 1, made));
                // A file layer's own adjustments change the file's picture
                // alone, as a group's change the group.
                if !stars {
                    push_own_adjustments(
                        &mut layers,
                        &mut omitted,
                        &mut mask_for,
                        &mut shared_wanted,
                        made,
                        &planned.own_steps,
                    );
                }
                continue;
            }
            StackEntry::Adjustment { layer } => (None, find(&layer), None),
            StackEntry::Band {
                layer,
                channel,
                clip,
            } => (Some(channel), find(&layer), clip),
        };
        let Some(channel) = at.and_then(|at| planned.channels.get(at)) else {
            // An adjustment of the layers beneath it.
            let Some(layer) = layer else { continue };
            let (operation, settings) = match &layer.source {
                LayerSource::Adjustment {
                    operation,
                    settings,
                } => (operation, settings),
                LayerSource::Adjust {
                    step:
                        StepRecord {
                            kind:
                                StepKind::Operation {
                                    operation,
                                    settings,
                                    ..
                                },
                            ..
                        },
                } if adjustment_kind(operation).is_some() => (operation, settings),
                LayerSource::Adjust { step } => {
                    if layer.visible {
                        if sampled_at.is_none() && reads_samples(step) {
                            sampled_at = Some(steps.len());
                            stacked.clear();
                        }
                        let mut parts = StackParts {
                            layers: &mut layers,
                            layer_bands: &mut layer_bands,
                            layer_stretches: &mut layer_stretches,
                            heals: &mut heals,
                            steps: &mut steps,
                            stacked: &mut stacked,
                        };
                        let pushed = push_step_layer(
                            &mut parts,
                            &mut omitted,
                            &mut mask_for,
                            &mut stretches,
                            StepContext {
                                bands,
                                picture_samples,
                                chains,
                            },
                            layer,
                            step,
                        );
                        match pushed {
                            Pushed::Layer => masked.push((layers.len() - 1, layer)),
                            Pushed::Channels(count) => masked
                                .extend((layers.len() - count..layers.len()).map(|at| (at, layer))),
                            // Every index into the old layers goes with them,
                            // and the picture starts again from the tool's
                            // image.
                            Pushed::Replaced => {
                                masked.clear();
                                shared_wanted.clear();
                                sampled_at = None;
                            }
                            Pushed::Nothing => {}
                        }
                    }
                    continue;
                }
                // A layer with pixels of its own, or a group, adjusts
                // nothing beneath it.
                LayerSource::Band { .. }
                | LayerSource::Step { .. }
                | LayerSource::Group
                | LayerSource::File { .. } => continue,
            };
            let Some(kind) = adjustment_kind(operation) else {
                continue;
            };
            let mask = mask_for(layer_strokes(layer));
            layers.push(Layer {
                opacity: if layer.visible { layer.opacity } else { 0.0 },
                mask,
                adjustment: Some((kind, amount_in(operation, settings))),
                ..plain_layer()
            });
            masked.push((layers.len() - 1, layer));
            continue;
        };
        let Some(band) = bands.band_of(&channel.channel) else {
            continue;
        };
        let (state, plane, blended, own_stages, display) =
            band_source(document, bands, band, channel, view_stretch, &mut omitted);
        states[band] = state;
        // Stars under a Star stretch are drawn from the planes of them
        // stretched, worked out from the whole
        // image at the amount set, or from them reduced.
        // A pane of the stars alone draws them so too, once the view has
        // reached the Star stretch step, so the step shows in its own pane.
        let alone_after_star_stretch = layer.is_none()
            && matches!(view.subject, Subject::Channel(_))
            && reaches_star_stretch(document, view.up_to, &channel.channel);
        let stretched = (!display && (layer.is_some() || alone_after_star_stretch))
            .then(|| {
                stretched_stars_planes(
                    document,
                    bands,
                    &channel.channel,
                    layer
                        .and_then(|layer| star_reduction(document, layer))
                        .map(|(amount, _)| amount),
                    &mut layer_planes,
                )
            })
            .flatten();
        // A layer of one input's stars with a Catalog color is multiplied
        // by the catalog's colors, star by star, in the layer's own group.
        // A layer drawn alone in gray shows the stars without it.
        let tint = layer
            .filter(|layer| {
                !planned.gray
                    && matches!(&layer.source, LayerSource::Band { band } if band.is_stars())
            })
            .and_then(|layer| {
                star_tint_planes(
                    bands,
                    band,
                    layer.star_catalog_color,
                    layer.star_catalog_change,
                    &mut layer_planes,
                )
            });
        // Stars a layer reduces are read from the plane of them reduced,
        // which is worked out from the whole image.
        // A background correction blended in by nothing leaves the slot free.
        let blended = blended.filter(|(_, amount)| *amount > 0.0);
        let blended = match (
            blended,
            layer
                .filter(|_| stretched.is_none())
                .and_then(|layer| star_reduction(document, layer)),
        ) {
            (blended, None) => blended,
            // The plane of the stars reduced is worked out from the band at
            // its state, background correction and all, so it stands in
            // for the band whole. Until one is known, the band is drawn
            // with its correction and no reduction.
            (corrected, Some((amount, inputs))) => {
                let linked: Vec<(usize, BandState)> = inputs
                    .iter()
                    .filter_map(|input| {
                        let other = bands.band_of(input)?;
                        let state = if other == band {
                            state
                        } else {
                            planned
                                .channels
                                .iter()
                                .find(|plan| &plan.channel == input)
                                .map_or_else(BandState::default, |plan| {
                                    band_source(
                                        document,
                                        bands,
                                        other,
                                        plan,
                                        view_stretch,
                                        &mut Vec::new(),
                                    )
                                    .0
                                })
                        };
                        Some((other, state))
                    })
                    .collect();
                linked
                    .iter()
                    .position(|(other, _)| *other == band)
                    .and_then(|pick| {
                        let key = |amount_milli: u32| DerivedKey {
                            kind: DerivedKind::ReducedStars { pick, amount_milli },
                            bands: linked.iter().map(|(band, _)| *band).collect(),
                            states: linked
                                .iter()
                                .map(|(_, state)| state.samples_state())
                                .collect(),
                            range: (0.0, 1.0),
                        };
                        let milli = reduction_milli(amount);
                        reduced_plane(bands, key(milli), &mut layer_planes, |known| {
                            match known.kind {
                                DerivedKind::ReducedStars { amount_milli, .. } => {
                                    (*known == key(amount_milli)).then_some(amount_milli)
                                }
                                _ => None,
                            }
                        })
                    })
                    .or(corrected)
            }
        };
        // The stars a tool took out of an input are stretched as that
        // input is, so the two go back together.
        let (stretched_as, like) = stretch_source(bands, &planned.inputs, band, channel);
        let stages = if stretched_as == band {
            own_stages
        } else {
            let (like_state, _, _, stages, _) = band_source(
                document,
                bands,
                stretched_as,
                &like,
                view_stretch,
                &mut omitted,
            );
            states[stretched_as] = like_state;
            stages
        };
        // A plane the store stretched has a table row of its own, which
        // leaves its samples as they are, and still says whose band it is.
        let stretched_as = if display {
            display_row_of(band)
        } else {
            stretched_as
        };
        // Stretched stars are display samples already, or linear stars
        // that their row's own transfer stretches as the canvas draws.
        let (plane, blended, stretched_as, stages) = match stretched {
            Some(StarPlanes {
                plane: stars,
                reduced,
                live,
            }) => (
                stars,
                reduced,
                DISPLAY_ROW,
                live.map(|transfer| vec![Stretch::Fixed(transfer)])
                    .unwrap_or_default(),
            ),
            None => (plane, blended, stretched_as, stages),
        };
        // A layer's own tool step whose result the canvas has: the layer is
        // drawn from that result, which holds its stretch and every own step
        // before the tool.
        let mut baked: Option<(usize, Uuid)> = None;
        if let Some(owner) = layer {
            for (at, step) in owner.steps.iter().enumerate() {
                if !crate::studio_model::is_tool_step(step) || !planned.own_steps.contains(&step.id)
                {
                    continue;
                }
                if tool_plane(bands, step.id, 0, false).is_some() {
                    baked = Some((at, step.id));
                } else {
                    omitted.push(not_run(step, Some(&owner.name)));
                }
            }
        }
        // The layer as it is before a tool of its own.
        let before_tool = (
            Layer {
                band: plane,
                blended,
                ..plain_layer()
            },
            stretched_as,
            stages,
        );
        let (shown, stretched_as, stages) = match baked {
            Some((_, step)) => (
                Layer {
                    band: tool_plane(bands, step, 0, false).expect("a result just found"),
                    ..plain_layer()
                },
                DISPLAY_ROW,
                Vec::new(),
            ),
            None => before_tool.clone(),
        };
        // The own steps after the tool's: those before it are in its result.
        let after_baked: Vec<Uuid> = match (baked, layer) {
            (Some((at, _)), Some(owner)) => owner.steps[at + 1..]
                .iter()
                .map(|step| step.id)
                .filter(|id| planned.own_steps.contains(id))
                .collect(),
            _ => planned.own_steps.clone(),
        };
        // The heals of the input alone change its samples before the
        // stretch, wherever the input is shown.
        let every_input_heal: Vec<&StepRecord> = channel
            .heals
            .iter()
            .filter_map(|id| document.step(*id))
            .map(|(_, step)| step)
            .collect();
        // A tool's result holds them already.
        let input_heals: Vec<&StepRecord> = if baked.is_none() {
            every_input_heal.clone()
        } else {
            Vec::new()
        };
        // The input's adjustments after its stretch, as far as the view
        // reaches.
        //
        // An adjustment of the input's group that works on the inputs
        // combined is left out here when the layer's group shows that
        // whole group of inputs: it is drawn once on the group ([`Document::inputs_shown_together`]).
        let on_group = layer
            .and_then(|layer| layer.group)
            .and_then(|group| together.get(&group));
        let drawn_here = |step: &&StepRecord| {
            !step.combined || on_group.is_none() || step.band.as_ref() != on_group
        };
        //
        // A layer that shows the input before its stretch has none of
        // them: they come after the stretch the layer leaves out.
        let after_stretch = !channel.before_stretch;
        let drawn_here = |step: &&StepRecord| after_stretch && drawn_here(step);
        let mut input_adjusted = input_adjustments(document, view.up_to, &channel.channel, true);
        input_adjusted.retain(drawn_here);
        // And its steps that work on the whole image, which run over the
        // input alone, in a group of their own.
        let mut input_step_layers =
            input_adjustments(document, view.up_to, &channel.channel, false);
        input_step_layers.retain(drawn_here);
        let input_label = document.input_label(&channel.channel);
        let Some(layer) = layer else {
            // A channel on its own is drawn in gray.
            let wrapped = !input_step_layers.is_empty();
            if wrapped {
                layers.push(Layer {
                    mark: Mark::GroupBegin,
                    ..plain_layer()
                });
            }
            layers.push(shown);
            layer_bands.push(stretched_as);
            layer_stretches.push(stages.clone());
            for step in input_heals {
                let mask = mask_for(heal_strokes(step));
                push_heal(&mut heals, layers.len() - 1, true, step, mask);
            }
            push_adjustment_steps(
                &mut layers,
                &mut omitted,
                &mut mask_for,
                &mut shared_wanted,
                &input_label,
                &input_adjusted,
            );
            for step in &input_step_layers {
                let reads = reads_samples(step);
                push_own_step_layer(
                    &mut StackParts {
                        layers: &mut layers,
                        layer_bands: &mut layer_bands,
                        layer_stretches: &mut layer_stretches,
                        heals: &mut heals,
                        steps: &mut steps,
                        stacked: &mut stacked,
                    },
                    &mut omitted,
                    &mut mask_for,
                    &mut stretches,
                    StepContext {
                        bands,
                        picture_samples,
                        chains,
                    },
                    (&mut sampled_at, reads),
                    step,
                );
            }
            if wrapped {
                layers.push(Layer {
                    mark: Mark::GroupEnd,
                    ..plain_layer()
                });
            }
            continue;
        };
        let mask = mask_for(layer_strokes(layer));
        mask_of.insert(layer.id, mask);
        // A clipped layer shows only inside the mask of the layer it is
        // clipped to, and not at all while that layer is hidden.
        let base = clip.and_then(|base| find(&base));
        let clip_mask = match base {
            None => None,
            Some(base) => match mask_of.get(&base.id) {
                Some(mask) => *mask,
                // The layer it is clipped to is not in this view.
                None => {
                    let mask = mask_for(layer_strokes(base));
                    mask_of.insert(base.id, mask);
                    mask
                }
            },
        };
        let hidden = !layer.visible || base.is_some_and(|base| !base.visible);
        // One input's layer on its own is drawn in gray at full strength.
        let gray = planned.gray;
        let color = if gray {
            [1.0; 3]
        } else {
            layer.color.unwrap_or([1.0; 3])
        };
        let opacity = match (gray, hidden) {
            (true, _) => 1.0,
            (false, true) => 0.0,
            (false, false) => layer.opacity,
        };
        let blend = if gray {
            Blend::Normal
        } else {
            blend_of(layer.blend)
        };
        // A tool of the layer's own with an opacity below 1 or a mask is
        // mixed with the layer as it was before the tool: the two are a
        // group, the tool's result over the layer, and the group takes the
        // layer's place in the stack.
        let mixed = baked
            .map(|(at, _)| (at, &layer.steps[at]))
            .filter(|(_, tool)| tool.opacity < 1.0 || tool.mask.is_some());
        let mixed = match mixed {
            None => None,
            Some((_, tool)) if !can_mix_tool(&layers) => {
                omitted.push(format!(
                    "opacity and mask of {} on {}",
                    tool.kind.name(),
                    layer.name
                ));
                None
            }
            mixed => mixed,
        };
        // The layer before the tool and the tool's result, when mixed.
        let mut mixed_at: Option<[usize; 2]> = None;
        // The layer's own steps that work on the whole image, such as Tone
        // and color: the compositor runs a step over what is blended
        // beneath it, so the layer and those steps are a group of their
        // own, which takes the layer's opacity, blend and mask.
        //
        // The input's own such steps come first: they change the input
        // wherever it is shown, before any layer's steps.
        let own_step_layers: Vec<&StepRecord> = if mixed.is_none() && !gray {
            input_step_layers
                .iter()
                .copied()
                .chain(layer.steps.iter().filter(|step| {
                    after_baked.contains(&step.id)
                        && matches!(step.kind, StepKind::Operation { .. })
                        && !crate::studio_model::is_tool_step(step)
                        && is_step_layer(step)
                }))
                .collect()
        } else {
            // A tool mixed with the layer before it is a group already.
            if mixed.is_some() {
                for step in &input_step_layers {
                    omitted.push(format!(
                        "{} of {input_label} (on {}, where a tool is mixed in)",
                        step.kind.name(),
                        layer.name
                    ));
                }
            }
            Vec::new()
        };
        // A tool mixed with the layer before it is a group already, and a
        // layer as deep in groups as Seiza's groups go has no room for the
        // group that holds the colors.
        let tint = match tint {
            Some(_) if mixed.is_some() || !can_tint_stars(&layers) => {
                omitted.push(format!("catalog color of the stars on {}", layer.name));
                None
            }
            tint => tint,
        };
        let wrapped = !own_step_layers.is_empty() || tint.is_some();
        match mixed {
            None if wrapped => {
                layers.push(Layer {
                    mark: Mark::GroupBegin,
                    ..plain_layer()
                });
                layers.push(Layer { color, ..shown });
                layer_bands.push(stretched_as);
                layer_stretches.push(stages.clone());
            }
            None => {
                layers.push(Layer {
                    color,
                    opacity,
                    blend,
                    mask,
                    clip: clip_mask,
                    ..shown
                });
                layer_bands.push(stretched_as);
                layer_stretches.push(stages.clone());
            }
            Some((at, tool)) => {
                layers.push(Layer {
                    mark: Mark::GroupBegin,
                    ..plain_layer()
                });
                // The layer before the tool, with its heals and its own
                // steps up to the tool.
                layers.push(Layer {
                    color,
                    ..before_tool.0
                });
                layer_bands.push(before_tool.1);
                layer_stretches.push(before_tool.2.clone());
                let before_at = layers.len() - 1;
                mixed_at = Some([before_at, before_at]);
                for step in &every_input_heal {
                    let mask = mask_for(heal_strokes(step));
                    push_heal(&mut heals, before_at, true, step, mask);
                }
                let earlier: Vec<Uuid> = layer.steps[..at]
                    .iter()
                    .map(|step| step.id)
                    .filter(|id| planned.own_steps.contains(id))
                    .collect();
                for step in layer.steps[..at].iter().filter(|step| {
                    earlier.contains(&step.id) && matches!(step.kind, StepKind::Heal { .. })
                }) {
                    let mask = mask_for(heal_strokes(step));
                    push_heal(&mut heals, before_at, false, step, mask);
                }
                push_adjustment_steps(
                    &mut layers,
                    &mut omitted,
                    &mut mask_for,
                    &mut shared_wanted,
                    &input_label,
                    &input_adjusted,
                );
                push_own_adjustments(
                    &mut layers,
                    &mut omitted,
                    &mut mask_for,
                    &mut shared_wanted,
                    layer,
                    &earlier,
                );
                // The tool's result over it, as much as the step's opacity
                // and mask let through.
                layers.push(Layer {
                    color,
                    opacity: tool.opacity,
                    mask: mask_for(mask_strokes(&tool.mask)),
                    range: range_of(&tool.mask),
                    ..shown
                });
                layer_bands.push(stretched_as);
                layer_stretches.push(stages.clone());
                if let Some(members) = &mut mixed_at {
                    members[1] = layers.len() - 1;
                }
                if let Some(MaskRecord::Shared { mask, inverted }) = &tool.mask {
                    shared_wanted.push((
                        layers.len() - 1,
                        *mask,
                        *inverted,
                        format!("{} of {}", tool.kind.name(), layer.name),
                    ));
                }
                layers.push(Layer {
                    mark: Mark::GroupEnd,
                    opacity,
                    blend,
                    mask,
                    clip: clip_mask,
                    ..plain_layer()
                });
            }
        }
        let shown_at = layers.len() - 1;
        // A wrapped layer's mask is its group's, pushed after its steps.
        if !wrapped {
            masked.push((shown_at, layer));
            // Clipped to a layer behind a shared mask, it is behind that
            // mask too.
            if let Some(base) = base
                && !gray
                && let Some(MaskRecord::Shared { mask, inverted }) = &base.mask
            {
                shared_wanted.push((shown_at, *mask, *inverted, layer.name.clone()));
            }
        }
        for step in input_heals {
            let mask = mask_for(heal_strokes(step));
            push_heal(&mut heals, shown_at, true, step, mask);
        }
        // The layer's own edits change it before it is blended. Its heals
        // change the stretched layer; its adjustments follow.
        let own_heals = layer.steps.iter().filter(|step| {
            after_baked.contains(&step.id) && matches!(step.kind, StepKind::Heal { .. })
        });
        for step in own_heals {
            let mask = mask_for(heal_strokes(step));
            match mixed_at {
                // A group is not healed, so a heal after a mixed tool heals
                // the layer before the tool and the tool's result alike,
                // which are then mixed as they were.
                Some(members) => {
                    for member in members {
                        push_heal(&mut heals, member, false, step, mask);
                    }
                }
                None => push_heal(&mut heals, shown_at, false, step, mask),
            }
        }
        // The input's adjustments come first; in a mixed tool's group they
        // went with the layer before the tool.
        if mixed_at.is_none() {
            push_adjustment_steps(
                &mut layers,
                &mut omitted,
                &mut mask_for,
                &mut shared_wanted,
                &input_label,
                &input_adjusted,
            );
        }
        push_own_adjustments(
            &mut layers,
            &mut omitted,
            &mut mask_for,
            &mut shared_wanted,
            layer,
            &after_baked,
        );
        if let Some(planes) = tint {
            // The catalog's colors as an image of multipliers, red, green
            // and blue, multiplied over the layer and its adjustments. The
            // planes hold them divided by their range, which each layer's
            // color multiplies back.
            layers.push(Layer {
                mark: Mark::GroupBegin,
                ..plain_layer()
            });
            push_channels(
                &mut layers,
                &mut layer_bands,
                &mut layer_stretches,
                &planes,
                false,
            );
            let range = crate::derived::star_tint_range(layer.star_catalog_change);
            let pushed = layers.len() - planes.len();
            for tint in &mut layers[pushed..] {
                tint.color = tint.color.map(|value| value * range);
            }
            layers.push(Layer {
                mark: Mark::GroupEnd,
                blend: Blend::Multiply,
                ..plain_layer()
            });
        }
        if wrapped {
            // Each step at its own opacity, within its own mask, over the
            // layer alone.
            for step in &own_step_layers {
                let reads = reads_samples(step);
                push_own_step_layer(
                    &mut StackParts {
                        layers: &mut layers,
                        layer_bands: &mut layer_bands,
                        layer_stretches: &mut layer_stretches,
                        heals: &mut heals,
                        steps: &mut steps,
                        stacked: &mut stacked,
                    },
                    &mut omitted,
                    &mut mask_for,
                    &mut stretches,
                    StepContext {
                        bands,
                        picture_samples,
                        chains,
                    },
                    (&mut sampled_at, reads),
                    step,
                );
            }
            layers.push(Layer {
                mark: Mark::GroupEnd,
                opacity,
                blend,
                mask,
                clip: clip_mask,
                ..plain_layer()
            });
            let end_at = layers.len() - 1;
            masked.push((end_at, layer));
            if let Some(base) = base
                && let Some(MaskRecord::Shared { mask, inverted }) = &base.mask
            {
                shared_wanted.push((end_at, *mask, *inverted, layer.name.clone()));
            }
        }
        // The stars the layer's star removal took out go back right after
        // it, screened over the stack in the layer's color.
        let stars = baked.and_then(|(at, step)| {
            let record = &layer.steps[at];
            (crate::late_tools::stars_shown(record) && !gray)
                .then(|| tool_plane(bands, step, 0, true))
                .flatten()
        });
        if let Some(stars) = stars {
            let shown = &layers[shown_at];
            layers.push(Layer {
                band: stars,
                blend: Blend::Screen,
                color,
                // Stars a mixed star removal took out go back as far as the
                // removal shows.
                opacity: shown.opacity * mixed.map_or(1.0, |(_, tool)| tool.opacity),
                mask: shown.mask,
                clip: shown.clip,
                ..plain_layer()
            });
            layer_bands.push(DISPLAY_ROW);
            layer_stretches.push(Vec::new());
        }
    }

    // The shared masks the entries are behind: the entry's place in
    // `layers`, the mask, whether it is inverted, and a name to report.
    // The layers of a group whose layers pass through blend straight onto
    // what is beneath them, each limited by the group's opacity and masks.
    for (at, layer) in masked.clone() {
        for group in document.ancestors(layer.id) {
            let Some(group) = find(&group).filter(|group| group.pass_through) else {
                continue;
            };
            let entry = &mut layers[at];
            entry.opacity *= if group.visible { group.opacity } else { 0.0 };
            let strokes = layer_strokes(group);
            if !strokes.is_empty() {
                if entry.clip.is_none() {
                    entry.clip = mask_for(strokes);
                } else {
                    entry.opacity = 0.0;
                    omitted.push(format!(
                        "{} (clipped, in masked pass-through {})",
                        layer.name, group.name
                    ));
                }
            }
            if let Some(MaskRecord::Shared { mask, inverted }) = &group.mask {
                shared_wanted.push((at, *mask, *inverted, layer.name.clone()));
            }
            // Its own adjustments apply to a group that blends on its own.
            if group.steps.iter().any(|step| step.enabled)
                && !omitted
                    .iter()
                    .any(|words| words.starts_with(&format!("the adjustments of {}", group.name)))
            {
                omitted.push(format!("adjustments of {} (pass-through)", group.name));
            }
        }
    }
    // A layer's range mask limits its entry: a band layer by the band, an
    // adjustment or a step by what it changes, a group by what it made.
    for (at, layer) in &masked {
        if let Some(range) = range_of(&layer.mask) {
            layers[*at].range = Some(range);
        }
    }
    let mut wanted: Vec<(usize, Uuid, bool, String)> = masked
        .into_iter()
        .filter_map(|(at, layer)| match &layer.mask {
            Some(MaskRecord::Shared { mask, inverted }) => {
                Some((at, *mask, *inverted, layer.name.clone()))
            }
            Some(MaskRecord::Painted(_) | MaskRecord::Range { .. }) | None => None,
        })
        .chain(shared_wanted)
        .collect();
    // A view of a mask draws white behind that mask, so the mask shows.
    if let Subject::Mask(id) = &view.subject {
        layers.push(Layer {
            mark: Mark::Solid,
            ..plain_layer()
        });
        wanted.push((layers.len() - 1, *id, false, "the mask".to_string()));
    }
    // A view of one layer's mask draws white behind everything that limits
    // the layer, as the compositor applies it to the layer: its painted
    // strokes, the shared mask behind it, and for a clipped layer the mask
    // of the layer it is clipped to.
    if let Subject::LayerMask(id) = &view.subject
        && let Some(owner) = find(id)
    {
        let base = (owner.clipped && !owner.source.is_adjustment())
            .then(|| clip_base(document, owner.id))
            .flatten();
        let hidden_base = base.is_some_and(|base| !base.visible);
        layers.push(Layer {
            mark: Mark::Solid,
            mask: mask_for(layer_strokes(owner)),
            clip: base.and_then(|base| mask_for(layer_strokes(base))),
            // Clipped to a hidden layer, the layer does not show at all.
            opacity: if hidden_base { 0.0 } else { 1.0 },
            ..plain_layer()
        });
        let at = layers.len() - 1;
        if let Some(MaskRecord::Shared { mask, inverted }) = &owner.mask {
            wanted.push((at, *mask, *inverted, format!("the mask of {}", owner.name)));
        }
        if let Some(base) = base
            && let Some(MaskRecord::Shared { mask, inverted }) = &base.mask
        {
            wanted.push((at, *mask, *inverted, format!("the mask of {}", owner.name)));
        }
        // A range of brightness follows the picture beneath the layer,
        // which this view does not draw.
        if range_of(&owner.mask).is_some() {
            omitted.push(format!(
                "the brightness range of {} (it follows the picture beneath)",
                owner.name
            ));
        }
    }
    // Each input of a mask is read with the stretch the view gives it,
    // from a row of the stretch tables: a layer's row when a layer shows
    // the input with that stretch, or a row of its own.
    // An input by name as a mask or a Pixel math step reads it: its band,
    // and a row of the stretch tables with the stretch the view gives it.
    macro_rules! read_band {
        ($input:expr) => {
            'band: {
                let Some((plan, band)) = planned
                    .inputs
                    .iter()
                    .find(|plan| plan.channel == *$input)
                    .zip(bands.band_of($input))
                else {
                    break 'band None;
                };
                let (state, plane, blended, own_stages, display) =
                    band_source(document, bands, band, plan, view_stretch, &mut omitted);
                states[band] = state;
                // The stars a tool took out of an input are stretched as that
                // input is, so the two go back together.
                let (stretched_as, like) = stretch_source(bands, &planned.inputs, band, plan);
                let stages = if stretched_as == band {
                    own_stages
                } else {
                    let (like_state, _, _, stages, _) = band_source(
                        document,
                        bands,
                        stretched_as,
                        &like,
                        view_stretch,
                        &mut omitted,
                    );
                    states[stretched_as] = like_state;
                    stages
                };
                // A plane the store stretched has a table row of its own, which
                // leaves its samples as they are.
                let stretched_as = if display {
                    display_row_of(band)
                } else {
                    stretched_as
                };
                let known =
                    layer_bands
                        .iter()
                        .zip(&layer_stretches)
                        .position(|(row_band, row_stages)| {
                            *row_band == stretched_as && *row_stages == stages
                        });
                let row = match known {
                    Some(row) => row,
                    None => {
                        layer_bands.push(stretched_as);
                        layer_stretches.push(stages.clone());
                        layer_bands.len() - 1
                    }
                };
                Some(MaskBand {
                    band: plane,
                    blended,
                    stretch_row: row,
                })
            }
        };
    }
    let mut computed: Vec<ComputedMask> = Vec::new();
    for (at, id, inverted, name) in wanted {
        let shared = document.mask(id);
        let inputs = shared.map_or(&[][..], |shared| shared.inputs.as_slice());
        let mut read = [None; crate::canvas::MAX_MASK_INPUTS];
        let mut found = 0;
        for (slot, input) in read.iter_mut().zip(inputs) {
            *slot = read_band!(input);
            found += usize::from(slot.is_some());
        }
        let Some(shared) = shared else {
            // A layer is never drawn without its mask.
            layers[at].opacity = 0.0;
            omitted.push(format!("{name} (its mask)"));
            continue;
        };
        // A mask written as pixel math is read again here. One that does
        // not read, or that names inputs in another order than the mask
        // lists them, is not drawn.
        //
        // The inputs chosen for a mask with no pixel math are multiplied.
        // The product of one or two inputs is drawn as it has always
        // been. The product of more is drawn as the pixel math that
        // gives the same mask, shape included.
        let product =
            (shared.expression.is_none() && inputs.len() > 2).then(|| shared.pixel_math());
        let expression = match shared.expression.as_deref().or(product.as_deref()) {
            None => Ok(None),
            Some(source) => seiza_compose::pixel_math::Expression::parse(source)
                .ok()
                .filter(|expression| expression.inputs() == inputs)
                .map(|expression| Some(std::sync::Arc::new(expression)))
                .ok_or(()),
        };
        let most = match &expression {
            Ok(Some(_)) => crate::canvas::MAX_MASK_INPUTS,
            _ => 2,
        };
        let constant = matches!(&expression, Ok(Some(_))) && inputs.is_empty();
        let Ok(expression) = expression else {
            layers[at].opacity = 0.0;
            omitted.push(format!("{name} (its pixel math)"));
            continue;
        };
        if found != inputs.len() || (inputs.is_empty() && !constant) || inputs.len() > most {
            layers[at].opacity = 0.0;
            omitted.push(format!("{name} (its mask)"));
            continue;
        }
        // An entry has one computed mask; one behind two is not drawn.
        if layers[at].computed.is_some() {
            layers[at].opacity = 0.0;
            omitted.push(format!("{name} (two shared masks)"));
            continue;
        }
        // Made only for a mask that is drawn, so an entry left out uploads
        // no strokes.
        //
        // What adds to the mask, then what takes away from it, each as a
        // mask of its own: the touch-ups, and the objects of the catalog
        // or the saturated stars for a mask of those.
        let added = mask_for(shared.added_parts());
        let removed = mask_for(shared.removed_parts());
        layers[at].computed = Some(computed.len());
        computed.push(ComputedMask {
            bands: read,
            expression,
            power_of_inverse: match shared.shape {
                MaskShape::PowerOfInverse => true,
                MaskShape::Value => false,
            },
            reach: shared.reach,
            grow: shared.grow,
            smoothing: shared.smoothing,
            added,
            removed,
            inverted,
        });
    }
    // The steps on top of the stack are drawn as Finish steps, which the
    // GPU draws with the pixels around each one: a heal, or Tone's local
    // contrast.
    // Each Pixel math step's inputs, by the names its expressions write.
    let mut math = Vec::new();
    for kind in steps.iter() {
        let FinishKind::PixelMath(step) = kind else {
            continue;
        };
        let reads: Vec<Option<MaskBand>> = step.names.iter().map(|name| read_band!(name)).collect();
        if reads.iter().any(Option::is_none) {
            omitted.push("an input of Pixel math (not in this picture)".to_string());
        }
        math.push((step.clone(), reads));
    }
    // A Pixel math step that reads inputs stays in the stack, where the
    // canvas has the inputs' tiles at hand; a Finish step has only the
    // picture.
    let reads_inputs =
        |kind: &FinishKind| matches!(kind, FinishKind::PixelMath(step) if !step.reads.is_empty());
    let mut on_top = Vec::new();
    // Of the steps drawn as Finish steps, how many lie beneath the place
    // the picture is sampled.
    let mut sampled_finish = 0;
    while let Some(last) = layers.last()
        && let Mark::Step(index) = last.mark
        && last.computed.is_none()
        && last.clip.is_none()
        && !reads_inputs(&steps[index])
    {
        on_top.push(FinishStep {
            kind: steps[index].clone(),
            opacity: last.opacity,
            mask: last.mask,
            range: last.range,
        });
        if sampled_at.is_none_or(|at| index < at) {
            sampled_finish += 1;
        }
        layers.pop();
    }
    on_top.reverse();
    // Steps of the stack drawn as Finish steps are part of the combined
    // picture. The samples of the combined picture leave out those from
    // where it is sampled up.
    let stacked_finish = sampled_finish;
    let finish = on_top;
    // Inputs whose first stretches the document links are analysed as one
    // set of samples. A view that draws one of them reads the others too,
    // each as this view's steps leave it, so an input alone is stretched
    // as it is in the picture.
    for group in document.stretch_links() {
        let link = stretch_link(document, &group[0]);
        let drawn = group
            .iter()
            .filter_map(|input| bands.band_of(input))
            .any(|band| states.get(band).is_some_and(|state| state.link == link));
        if !drawn || link == 0 {
            continue;
        }
        for input in &group {
            let Some((band, plan)) = bands
                .band_of(input)
                .zip(planned.inputs.iter().find(|plan| plan.channel == *input))
            else {
                continue;
            };
            if states.get(band).is_none_or(|state| state.link == link) {
                continue;
            }
            let (mut state, ..) =
                band_source(document, bands, band, plan, view_stretch, &mut Vec::new());
            state.link = link;
            states[band] = state;
        }
    }
    // The narrowband balance, once resolved for these stretches.
    let balance = balance_source(document, bands, &layer_bands, &layer_stretches, &states)
        .and_then(|source| {
            chains
                .balance
                .as_ref()
                .filter(|(id, _)| *id == source.id)
                .map(|(_, list)| list.clone())
        })
        .unwrap_or_default();
    // A step two rows read, such as an input's and its stars', is listed
    // once.
    let mut listed = std::collections::HashSet::new();
    omitted.retain(|words| listed.insert(words.clone()));
    let (shown, lit) = shown_and_lit(&layers);
    let scene = Scene {
        together: bands.drawn_together(&shown, &lit),
        computed,
        layers,
        layer_bands,
        layer_stretches,
        finish,
        stacked_finish,
        steps,
        balance,
        heals,
        masks,
        math,
        omitted,
        stretches: Arc::default(),
        version,
        headroom: document.headroom.unwrap_or(0.0),
        knee: document.hdr_knee.unwrap_or(tone_step::DEFAULT_HDR_KNEE),
        // Only the finished picture ends with the roll-off: a view of an
        // input, of a layer or of the picture before a step shows what
        // that place holds.
        ranges: bands.math_ranges.clone(),
        states_key: {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&format!("{states:?}"), &mut hasher);
            std::hash::Hasher::finish(&hasher)
        },
        roll_off: document.roll_off.filter(|_| {
            let finished = Place::Final.view();
            view.subject == finished.subject
                && view.up_to == finished.up_to
                && view.own_until.is_none()
        }),
        planes: Arc::new(bands.derived_planes()),
        wanted_planes: layer_planes.wanted,
        found_planes: layer_planes.found,
        place: None,
    };
    (scene, states, sampled_at)
}

#[path = "scene_masks.rs"]
mod masks;
#[path = "scene_stars.rs"]
mod stars;
pub use masks::*;
use stars::*;

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
