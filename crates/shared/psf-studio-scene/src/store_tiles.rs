//! A tile store on disk as the canvas's source of tiles and as the source
//! Seiza's CPU render reads.

use crate::derived::{BandRead, DerivedKey, DerivedKind, DerivedPlane};
use crate::image_steps::Region;
use crate::studio_model::{numbered, InputName};
use crate::studio_model::{RegionReader, StoreLevel, StudioError, TileStore};
use crate::tiles::{Pyramid, TileKey, TileSource, TILE};
use rayon::prelude::*;
use seiza_compose::picture::{
    CoreStage, LayeredStage, LuminanceCurveStage, Transfer, TransferStage,
};
use seiza_compose::ReferenceRegion;
use seiza_stretch::{
    CoreCompression, LayeredMaps, ResolvedCore, ResolvedCurve, ResolvedLayered,
    ResolvedSampleDomain, SampleDomain, SampleNormalization, StretchAnalysis, StretchConfig,
    StretchModel, StretchParams,
};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};

mod highlights;

/// A document read from a tile store.
pub struct StoreTiles {
    /// The picture's sources folder, which keeps the plate solve of its
    /// first stack: where a star layer's Catalog color finds the Gaia
    /// stars on the picture. `None` for a store opened without one.
    sources: Option<std::path::PathBuf>,
    /// Where the Gaia photometry catalog is read from.
    gaia: psf_studio_core::calibration::GaiaSource,
    highlights: highlights::Cache,
    /// Whether an HDR layered stretch's white is measured on a thread of
    /// its own while the stretch is drawn with the white of its maps.
    highlights_soon: std::sync::atomic::AtomicBool,
    levels: Vec<StoreLevel>,
    pyramid: Pyramid,
    bands: usize,
    /// What each band's samples are divided by on the way to the canvas.
    scales: Vec<f32>,
    /// The channels' names, when the store has them.
    names: Vec<String>,
    /// The channels that are already stretched for display, by name.
    display: Vec<String>,
    /// Each channel's states, by the channel's name, as the store's record
    /// lists them: the plane after each Linear step that changed it.
    states: BTreeMap<String, Vec<(StateKey, String, bool)>>,
}

/// Which step a stored state of a band is the result of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateKey {
    /// The step with this id.
    Step(uuid::Uuid),
    /// A store prepared before each step had a plane of its own: the band
    /// after all its tools.
    Tools,
    /// Such a store's band with its background corrected in full.
    Background,
}

/// One stored state of a band: the step it is the result of, the tile
/// channel that holds it, and whether it is a background correction in
/// full, which is blended into the state before it by the step's strength.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandStep {
    pub key: StateKey,
    pub channel: usize,
    pub correction: bool,
}

/// The states a store's record lists, by channel name. A record from
/// before each step had a plane of its own lists none; its planes
/// `<name>@tools` and `<name>@background` are then the band's states, in
/// the order the record says they ran.
fn record_states(
    record: &serde_json::Value,
    names: &[String],
) -> BTreeMap<String, Vec<(StateKey, String, bool)>> {
    if let Some(states) = record["states"].as_object() {
        return states
            .iter()
            .map(|(channel, states)| {
                let listed = states
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|state| {
                        let step = uuid::Uuid::parse_str(state["step"].as_str()?).ok()?;
                        Some((
                            StateKey::Step(step),
                            state["plane"].as_str()?.to_string(),
                            state["correction"].as_bool().unwrap_or(false),
                        ))
                    })
                    .collect();
                (channel.clone(), listed)
            })
            .collect();
    }
    let background_first = record["background_first"].as_bool().unwrap_or(false);
    let mut states = BTreeMap::new();
    for name in names.iter().filter(|name| name.is_stack()) {
        let has = |plane: &str| names.iter().any(|other| other == plane);
        let tools = format!("{name}@tools");
        let corrected = format!("{name}@background");
        let mut listed = Vec::new();
        if has(&tools) {
            listed.push((StateKey::Tools, tools, false));
        }
        if has(&corrected) {
            let state = (StateKey::Background, corrected, true);
            if background_first {
                listed.insert(0, state);
            } else {
                listed.push(state);
            }
        }
        if !listed.is_empty() {
            states.insert(name.clone(), listed);
        }
    }
    states
}

/// What a band's stretch is resolved from: Seiza's analysis of a sample of
/// the band at full resolution, as the samples are in the image.
pub struct BandStretch {
    source: Option<(Arc<StoreTiles>, BandRead)>,
    domain: ResolvedSampleDomain,
    analysis: StretchAnalysis,
    /// The analysed samples, from 0 to 1: what a second stretch of a chain
    /// is resolved from, after the first has been applied to them.
    unit: Vec<f32>,
    /// Whether the band is already stretched for display, so its stretch
    /// leaves its samples as they are.
    display: bool,
    /// The whole band at a quarter of the resolution, from 0 to 1 as the
    /// stretch reads it, with its width and height: what a layered
    /// stretch's maps are measured from.
    quarter: Option<Arc<(Vec<f32>, usize, usize)>>,
    /// The brightest sample the canvas draws of the band, as it is in the
    /// image: the top of an HDR picture's headroom. Shared by bands
    /// stretched together, so their colors keep up to it.
    brightest: Option<f32>,
    /// Layered maps measured before, by what moves them.
    maps: Mutex<Vec<(MapsKey, Arc<LayeredMaps>)>>,
    /// The analysis a masked stretch was last resolved from, with the
    /// white its samples end at; see [`Self::masked_analysis`].
    masked: Mutex<Option<(f32, Arc<StretchAnalysis>)>>,
    /// Why the store could not be read for the band's highlights, if a
    /// read failed.
    highlights_failure: Mutex<Option<String>>,
    /// Which band this is, in which state: what names the planes worked
    /// out for its stretch.
    band: usize,
    state: BandState,
    /// For red, green and blue stretched together: their luminance, which
    /// a layered stretch reads and each channel follows.
    linked: Option<Arc<LinkedLuminance>>,
}

/// A linked group of bands, their samples together, and their luminance in
/// the range they share when the group is red, green and blue.
type LinkedGroup<'a> = (&'a [usize], Vec<f32>, Option<Arc<LinkedLuminance>>);

/// The luminance of red, green and blue stretched together, as a layered
/// or a masked stretch reads it.
pub struct LinkedLuminance {
    reads: Vec<BandRead>,
    /// Red, green and blue, and each one's state.
    bands: Vec<usize>,
    states: Vec<BandState>,
    /// The analysis of the luminance's samples, from 0 to 1.
    analysis: StretchAnalysis,
    /// Those samples: what a masked stretch's analysis is made from, over
    /// its own range.
    unit: Vec<f32>,
    /// The luminance at a quarter of the resolution, from 0 to 1.
    quarter: Option<Arc<(Vec<f32>, usize, usize)>>,
    /// The brightest sample of the three bands, from 0 to 1 over their
    /// range, among their analysed samples and quarter-resolution copies:
    /// one white for the three until the canvas gives their brightest.
    brightest: f32,
    /// The analysis a masked stretch was last resolved from, with the
    /// white its samples end at.
    masked: Mutex<Option<(f32, Arc<StretchAnalysis>)>>,
}

impl LinkedLuminance {
    /// Seiza's analysis of the luminance's samples where `white` is 1, as
    /// [`BandStretch::masked_analysis`] is of a band's.
    fn masked_analysis(&self, white: f32) -> Result<Arc<StretchAnalysis>, String> {
        masked_analysis(&self.masked, &self.unit, white)
    }
}

/// Seiza's analysis of `unit` where `white` is 1. The last one is in
/// `kept`, since a stretch is resolved again each time a setting moves,
/// and the white moves only when the brightest sample does.
fn masked_analysis(
    kept: &Mutex<Option<(f32, Arc<StretchAnalysis>)>>,
    unit: &[f32],
    white: f32,
) -> Result<Arc<StretchAnalysis>, String> {
    if let Ok(kept) = kept.lock()
        && let Some((_, analysis)) = kept.as_ref().filter(|(of, _)| *of == white)
    {
        return Ok(analysis.clone());
    }
    let scaled: Vec<f32> = unit.iter().map(|sample| sample / white).collect();
    let analysis = StretchAnalysis::analyze(&scaled, 1, ANALYSIS_SAMPLES)
        .map(Arc::new)
        .map_err(|error| error.to_string())?;
    if let Ok(mut kept) = kept.lock() {
        *kept = Some((white, analysis.clone()));
    }
    Ok(analysis)
}

/// Every channel of an image at a quarter of the resolution, and their
/// width and height.
type Quarter = (Vec<Arc<Vec<f32>>>, (usize, usize));

/// What a layered stretch's maps depend on: the band's background
/// statistics, the core compression's settings and whether there is
/// contrast recovery and at what scale. The black point and background
/// target move the curve, not the maps.
type MapsKey = [u64; 7];

fn maps_key(layered: &ResolvedLayered) -> MapsKey {
    let hdr = layered.hdr.unwrap_or_default();
    let recovery = if layered.params.contrast_recovery > 0.0 {
        f64::from(layered.params.scale_separation)
    } else {
        0.0
    };
    [
        layered.median.to_bits(),
        layered.noise.to_bits(),
        u64::from(layered.hdr.is_some()),
        hdr.core_compression.to_bits(),
        hdr.core_threshold.to_bits(),
        hdr.core_scale.to_bits(),
        recovery.to_bits(),
    ]
}

/// The maps key of a core compression: apart from every layered stretch's
/// by its third entry.
fn core_key(core: &ResolvedCore) -> MapsKey {
    [
        core.median.to_bits(),
        core.noise.to_bits(),
        2,
        core.params.amount.to_bits(),
        core.params.threshold.to_bits(),
        core.params.scale.to_bits(),
        0,
    ]
}

/// One stage of a band's stretch: one of Seiza's stretches, or core
/// compression, which brings a bright core's broad glow down before the
/// stretch that follows it. A plane worked out already scaled, such as the
/// stars under the Star stretch, has a transfer of its own instead, which
/// the canvas applies as it is ([`Stretch::Fixed`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Stretch {
    Model(StretchModel),
    Core(CoreCompression),
    /// The whole transfer of a plane that is not one of the store's bands:
    /// the only stage of its row, which no analysis resolves.
    Fixed(seiza_compose::picture::Transfer),
    /// The band with no stretch, for looking: a view stretch of None. The
    /// band is drawn in proportion, from its range's black to its brightest
    /// sample at white, so a star's value is its share of the brightest
    /// star's. The only stage of its row.
    Unstretched,
}

impl From<StretchModel> for Stretch {
    fn from(model: StretchModel) -> Self {
        Stretch::Model(model)
    }
}

/// What a plane stretched for display is divided by on the way to the
/// canvas: the brightest value an HDR stretch gives, at the most headroom.
/// An SDR plane runs from 0 to 1 within it.
fn display_scale() -> f32 {
    seiza_compose::tone::extended_srgb_encode(seiza_compose::tone::MAX_HEADROOM.exp2())
}

/// The highest output a roll-off to white may start at. A roll-off that
/// starts nearer white than this changes nothing a display shows.
const ROLL_OFF_KNEE_LIMIT: f64 = 0.999;

/// How much brighter than the quarter-resolution level's largest sample a
/// band's largest sample at full resolution may be: those samples are means
/// of sixteen.
const QUARTER_MARGIN: f32 = 1.25;

/// About how many samples of each channel a band's stretch is resolved
/// from, evenly over the whole image.
const WHOLE_SAMPLES: usize = 600_000;

/// The samples Seiza analyses per band, at most.
const ANALYSIS_SAMPLES: usize = 300_000;

impl BandStretch {
    /// Analyses one band's samples, as they are in the image.
    fn analyse(samples: &[f32]) -> Result<Self, String> {
        let finite: Vec<f32> = samples
            .iter()
            .copied()
            .filter(|sample| sample.is_finite())
            .collect();
        if finite.is_empty() {
            return Err("a band has no finite samples".to_string());
        }
        let domain = SampleDomain::PhysicalLinear {
            normalization: SampleNormalization::default(),
        }
        .resolve(&finite, 1)
        .map_err(|error| error.to_string())?;
        let unit = domain
            .apply(&finite, 1)
            .map_err(|error| error.to_string())?;
        let analysis = StretchAnalysis::analyze(&unit, 1, ANALYSIS_SAMPLES)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            domain,
            analysis,
            unit,
            display: false,
            quarter: None,
            brightest: None,
            source: None,
            maps: Mutex::new(Vec::new()),
            masked: Mutex::new(None),
            highlights_failure: Mutex::new(None),
            band: 0,
            state: BandState::default(),
            linked: None,
        })
    }

    /// The maps of a layered `curve` over this band, measured from its
    /// quarter-resolution copy, or taken from the last measure with the
    /// same settings. `None` for another curve or a band with no copy.
    ///
    /// `linked` says the curve reads the luminance of red, green and blue
    /// stretched together. An HDR layered stretch's white is the larger of
    /// the maps' and the store's at full resolution, which a store that
    /// measures in the background ([`StoreTiles::measure_highlights_soon`])
    /// gives once it is measured.
    fn layered_maps(
        &self,
        curve: &ResolvedCurve,
        quarter: Option<&Arc<(Vec<f32>, usize, usize)>>,
        linked: bool,
    ) -> Option<Arc<LayeredMaps>> {
        let ResolvedCurve::Layered(layered) = curve else {
            return None;
        };
        let quarter = quarter?;
        let mut key = maps_key(layered);
        // The maps of the linked luminance are apart from the band's own,
        // which draw it until the luminance plane is worked out.
        if linked {
            key[2] |= 4;
        }
        // The maps as measured, before the white is known at full
        // resolution, are apart from the finished ones.
        let unfinished = {
            let mut key = key;
            key[2] |= 8;
            key
        };
        let known = |key: &MapsKey| {
            let known = self.maps.lock().ok()?;
            let (_, maps) = known.iter().find(|(other, _)| other == key)?;
            Some(maps.clone())
        };
        let keep = |key: MapsKey, maps: &Arc<LayeredMaps>| {
            if let Ok(mut known) = self.maps.lock() {
                // A few settings back and forth are kept, not every one.
                if known.len() == 6 {
                    known.remove(0);
                }
                known.push((key, maps.clone()));
            }
        };
        if let Some(maps) = known(&key) {
            return Some(maps);
        }
        // The band's lock is not held while its maps are measured or its
        // store is read.
        let measured = known(&unfinished).unwrap_or_else(|| {
            let (samples, width, height) = quarter.as_ref();
            let maps = Arc::new(layered.measure(samples, *width, *height));
            keep(unfinished, &maps);
            maps
        });
        if layered.hdr.is_none() {
            return Some(measured);
        }
        // The stretch's tail ends at the brightest sample after the core
        // compression, which the maps, at a quarter of the resolution, do
        // not hold: a star's core, a comet's nucleus. It is measured from
        // the store at full resolution.
        let with_white = |white: f32| {
            Arc::new(LayeredMaps {
                white: measured.white.max(white),
                ..(*measured).clone()
            })
        };
        // Until it is measured, and for a band with no store, a roll-off to
        // white ends at the band's brightest sample as it is in the image,
        // so no star's core is above it. An HDR picture's tail ends at the
        // maps' white: the brightest sample before the core compression
        // would take the top of the headroom from the structure the
        // compression brought down.
        let meanwhile = || {
            self.brightest_unit()
                .filter(|_| layered.rolls_off_to_white())
                .map_or_else(|| measured.clone(), with_white)
        };
        let source = match &self.source {
            // Red, green and blue wait for their luminance plane: their
            // white is their luminance's.
            Some(source) if self.linked.is_none() || linked => source,
            _ => return Some(meanwhile()),
        };
        let (store, read) = source;
        let asked = highlights::Asked {
            reads: self
                .linked
                .as_ref()
                .map_or(std::slice::from_ref(read), |group| group.reads.as_slice()),
            range: self.domain.input_range(),
            layered,
            maps: &measured,
        };
        let white = if store.measures_highlights_soon() {
            store.highlights.measure_soon(store, &asked)
        } else {
            Some(store.highlights.measure(store, &asked))
        };
        match white {
            // The measured white is Seiza's choice between the store's
            // brightest sample and the maps' white: it leaves out the
            // maps' white when a hot pixel set it.
            Some(Ok(white)) => {
                let maps = Arc::new(LayeredMaps {
                    white,
                    ..(*measured).clone()
                });
                keep(key, &maps);
                Some(maps)
            }
            Some(Err(error)) => {
                if let Ok(mut failure) = self.highlights_failure.lock() {
                    *failure = Some(error);
                }
                Some(meanwhile())
            }
            None => Some(meanwhile()),
        }
    }

    /// Why the band's highlights could not be measured from its store at
    /// full resolution, when a layered stretch asked for them and the read
    /// failed. The stretch is then drawn with the white of its maps, at a
    /// quarter of the resolution.
    pub fn highlights_failure(&self) -> Option<String> {
        self.highlights_failure.lock().ok()?.clone()
    }

    /// The maps of a core compression of the band, measured from its
    /// quarter-resolution copy and kept for the settings that made them.
    fn core_maps(&self, core: &ResolvedCore) -> Option<Arc<LayeredMaps>> {
        let quarter = self.quarter.as_ref()?;
        let key = core_key(core);
        let mut known = self.maps.lock().ok()?;
        if let Some((_, maps)) = known.iter().find(|(other, _)| *other == key) {
            return Some(maps.clone());
        }
        let (samples, width, height) = quarter.as_ref();
        let maps = Arc::new(core.measure(samples, *width, *height));
        if known.len() == 4 {
            known.remove(0);
        }
        known.push((key, maps.clone()));
        Some(maps)
    }

    /// The tail that takes `curve` into an HDR picture's `headroom`: from a
    /// knee at three quarters of SDR white to the peak at the band's
    /// brightest, measured over the whole band at a quarter of its
    /// resolution. `None` without that copy, or when the curve has no room
    /// for a tail.
    fn hdr_tail(
        &self,
        curve: ResolvedCurve,
        (headroom, knee): (f64, f64),
        compressed_white: Option<f32>,
    ) -> Option<seiza_stretch::HdrTail> {
        let (samples, _, _) = self.quarter.as_deref()?;
        // The tail reaches the peak at the band's brightest, which is often
        // above the 1 of the stretch's range: a range set at a percentile
        // leaves a bright core above it, and a tail that ended at 1 would
        // put that core at the peak, flat.
        let quarter = samples
            .iter()
            .copied()
            .filter(|sample| sample.is_finite())
            .fold(0.0_f32, f32::max);
        let brightest = self.brightest_unit();
        let plain = brightest.map_or(quarter, |brightest| brightest.max(quarter));
        // After core compression the brightest is what the compression
        // leaves of it: of large structure, which is what reaches the top
        // of an HDR picture's headroom. A roll-off to white ends at the
        // brightest sample instead, compressed or not, so that no star's
        // core is above it.
        let white = match compressed_white {
            Some(compressed) if headroom > 0.0 => compressed,
            Some(compressed) => compressed.max(plain),
            None => plain,
        };
        // A generalized hyperbolic stretch's own HDR settings shape how it
        // enters an HDR picture's headroom. Outside one they are not shown
        // and change nothing: the roll-off leaves at the picture's knee.
        let read = match curve {
            ResolvedCurve::Ghs(ghs) if headroom <= 0.0 => StretchConfig {
                model: StretchModel::Ghs(seiza_stretch::GhsParams {
                    headroom_start: None,
                    headroom_strength: 1.0,
                    ..ghs.params()
                }),
                color_strategy: Default::default(),
                max_analysis_samples: ANALYSIS_SAMPLES,
            }
            .resolve_explicit(1)
            .ok()
            .and_then(|plan| plan.curves().first().copied())
            .unwrap_or(curve),
            other => other,
        };
        // A curve whose own white point is above the range's white, such as
        // a GHS with its white moved up toward a comet's head, already
        // draws part of what is above the range's white. Outside an HDR
        // picture the roll-off then starts as much nearer white as the
        // curve's white is to the band's brightest: at the picture's knee
        // for a white at the range's, and not at all for a curve that
        // reaches the brightest, which clips nothing and is drawn as it
        // is. In between the roll-off shortens evenly, so moving the white
        // point moves the picture evenly.
        let mut knee = knee;
        if headroom <= 0.0 && read.map(1.0) < 1.0 && plain > 1.0 {
            if read.map(plain) < 1.0 {
                return None;
            }
            // Where the curve reaches white, between the range's white and
            // the brightest.
            let (mut below, mut at_white) = (1.0_f32, plain);
            for _ in 0..32 {
                let middle = 0.5 * (below + at_white);
                if read.map(middle) < 1.0 {
                    below = middle;
                } else {
                    at_white = middle;
                }
            }
            let clipped = f64::from(((plain - at_white) / (plain - 1.0)).clamp(0.0, 1.0));
            knee = 1.0 - (1.0 - knee) * clipped;
            if knee > ROLL_OFF_KNEE_LIMIT {
                return None;
            }
        }
        seiza_stretch::HdrTail::resolve(
            read,
            seiza_stretch::HdrTailParams {
                headroom,
                knee,
                white: f64::from(white),
                // With no headroom the tail is a roll-off to white, which
                // turns to its own slope sooner, so star cores keep apart.
                relax: if headroom > 0.0 {
                    seiza_stretch::HdrTailParams::default().relax
                } else {
                    seiza_stretch::ROLL_OFF_RELAX
                },
            },
        )
    }

    /// The white a masked stretch that is the band's first works up to: the
    /// band's brightest sample in the stretch's range, and at least the
    /// range's white, 1.
    ///
    /// The range's white is the brightness one sample in a thousand
    /// exceeds, and the sky is often a tenth of the way there: brighter
    /// than the stretch's target, so it would have nothing to lift, and
    /// every star would be drawn as white. Up to the brightest sample the
    /// sky is far below the target, and the stretch brings it up while the
    /// stars stay under white, which is what the stretch is for.
    ///
    /// Until the canvas gives the band's brightest sample, it is the
    /// brightest of the quarter-resolution copy and of the analysed
    /// samples. Red, green and blue stretched together have one white: the
    /// brightest of the three.
    fn masked_white(&self) -> f32 {
        let brightest = |samples: &[f32]| {
            samples
                .iter()
                .copied()
                .filter(|sample| sample.is_finite())
                .fold(0.0_f32, f32::max)
        };
        let quarter = self
            .quarter
            .as_deref()
            .map_or(0.0, |(samples, _, _)| brightest(samples));
        self.brightest_unit()
            .map_or_else(
                || quarter.max(brightest(&self.unit)),
                |own| own.max(quarter),
            )
            .max(self.linked.as_ref().map_or(0.0, |linked| linked.brightest))
            .max(1.0)
    }

    /// Seiza's analysis of the band's samples where `white` is 1: what a
    /// masked stretch that is the band's first is resolved from. The last
    /// one is kept, since a stretch is resolved again each time a setting
    /// moves, and the white moves only when the band's brightest does.
    fn masked_analysis(&self, white: f32) -> Result<Arc<StretchAnalysis>, String> {
        masked_analysis(&self.masked, &self.unit, white)
    }

    /// The band's brightest sample in the stretch's range, where the
    /// range's white is 1. `None` when the canvas has not given one.
    fn brightest_unit(&self) -> Option<f32> {
        self.brightest
            .and_then(|brightest| self.domain.apply(&[brightest], 1).ok())
            .and_then(|unit| unit.first().copied())
            .filter(|unit| unit.is_finite())
    }

    /// Gives the band its quarter-resolution copy, `width` by `height`
    /// samples as they are in the image.
    fn set_quarter(&mut self, samples: &[f32], width: usize, height: usize) {
        if let Ok(unit) = self.domain.apply(samples, 1) {
            self.quarter = Some(Arc::new((unit, width, height)));
        }
    }

    /// `level`, as a sample is in the image, from 0 to 1 as the stretch
    /// reads it.
    fn in_range(&self, level: f64) -> Option<f64> {
        let unit = self.domain.apply(&[level as f32], 1).ok()?;
        unit.first().map(|unit| f64::from(*unit))
    }

    /// Gives the analysis the level of the sky, from 0 to 1 as the stretch
    /// reads it: what a layered stretch that reads its background from the
    /// sky is resolved from.
    fn set_sky(&mut self, sky: Option<f64>) {
        self.analysis = self.analysis.clone().with_sky(sky);
    }

    /// The band's stretch as a transfer of its samples, as they are in the
    /// image: Seiza's mapping of the band onto the unit range, then the
    /// stretches in `stages` in order, each resolved by Seiza and kept
    /// within 0 to 1. Each stage after the first is resolved from the
    /// band's samples as the stages before it left them, as Seiza's stretch
    /// stack does. With no stage the band is left linear, kept within 0 to
    /// 1.
    ///
    /// `nudge` is added to the background target of every automatic
    /// midtones stage; the benchmark uses it to time a stretch change.
    ///
    /// A stage Seiza refuses is left out. A layered stretch reads maps of
    /// the whole band at a quarter of its resolution. `hdr` is the
    /// picture's headroom in stops (0 for an SDR picture), which every
    /// stretch reaches into, and its knee: the output where a stretch other
    /// than the HDR layered one turns into its continuation there.
    ///
    /// A layered stretch reads planes worked out from the whole image: the
    /// luminance of red, green and blue stretched together, and the fine
    /// blur star-core compression needs. A masked stretch of red, green
    /// and blue reads that luminance too. `planes` gives the tile channel
    /// of one that is done; one that is not is added to `missing`, and the
    /// stretch is drawn without it meanwhile.
    pub fn transfer<S: Clone + Into<Stretch>>(
        &self,
        stages: &[S],
        nudge: f64,
        hdr: (f64, f64),
        planes: &dyn Fn(&DerivedKey) -> Option<usize>,
        missing: &mut Vec<DerivedKey>,
    ) -> Transfer {
        self.transfer_noting(stages, nudge, hdr, planes, missing, &mut Vec::new())
    }

    /// [`Self::transfer`], with Seiza's reason for each stage it refuses
    /// added to `refused`. A refused stage is left out of the transfer, so
    /// the band is drawn without it.
    pub fn transfer_noting<S: Clone + Into<Stretch>>(
        &self,
        stages: &[S],
        nudge: f64,
        hdr: (f64, f64),
        planes: &dyn Fn(&DerivedKey) -> Option<usize>,
        missing: &mut Vec<DerivedKey>,
        refused: &mut Vec<String>,
    ) -> Transfer {
        let (headroom, knee) = hdr;
        let unit = TransferStage::Clamp {
            low: 0.0,
            high: 1.0,
        };
        // A band stretched for display is shown as it is.
        if self.display {
            return Transfer::of([unit]);
        }
        let mut transfer = vec![TransferStage::Domain(self.domain)];
        // A band looked at with no stretch is drawn in proportion up to its
        // brightest sample. The range's white is the brightness one sample
        // in a thousand exceeds, so with white there every star would be
        // above it, and all of them would be drawn at or near white.
        if stages
            .iter()
            .cloned()
            .any(|stage| stage.into() == Stretch::Unstretched)
        {
            let white = self.brightest_unit().map_or(1.0, |unit| unit.max(1.0));
            transfer.extend([
                TransferStage::Curve(ResolvedCurve::Linear {
                    black: 0.0,
                    white: f64::from(white),
                }),
                unit,
            ]);
            return Transfer::of(transfer);
        }
        // The band's samples as the stages so far left them. They are only
        // needed from the second stage on.
        let mut seen: Option<Vec<f32>> = None;
        // The brightest value the stages so far give: above 1 once an HDR
        // stretch reaches into the headroom, which later stretches keep.
        let mut peak = 1.0_f32;
        // Core compression goes in front of the first stretch, unless that
        // stretch is a layered one, which reads maps of its own, or a
        // masked one, which holds bright cores back itself and works up to
        // the band's brightest sample.
        let all: Vec<Stretch> = stages.iter().cloned().map(Into::into).collect();
        let first_takes_core = all.iter().find_map(|stage| match stage {
            Stretch::Model(model) => Some(!matches!(
                model,
                StretchModel::Layered(_) | StretchModel::LayeredHdr(_) | StretchModel::Masked(_)
            )),
            Stretch::Core(_) | Stretch::Fixed(_) | Stretch::Unstretched => None,
        });
        let mut compressed_white = None;
        if first_takes_core == Some(true)
            && let Some(params) = all.iter().find_map(|stage| match stage {
                Stretch::Core(params) if params.amount > 0.0 => Some(*params),
                _ => None,
            })
            && let Ok(core) = ResolvedCore::from_analysis(params, &self.analysis)
            && let Some(maps) = self.core_maps(&core)
        {
            compressed_white = Some(maps.white);
            transfer.push(TransferStage::Core(CoreStage::new(core, maps)));
        }
        let stages: Vec<StretchModel> = all
            .into_iter()
            .filter_map(|stage| match stage {
                Stretch::Model(model) => Some(model),
                Stretch::Core(_) | Stretch::Fixed(_) | Stretch::Unstretched => None,
            })
            .collect();
        for (at, stage) in stages.iter().enumerate() {
            let model = match stage {
                StretchModel::AutoMtf(params) if nudge != 0.0 => {
                    StretchModel::AutoMtf(StretchParams {
                        target_median: (params.target_median + nudge).clamp(0.05, 0.5),
                        ..*params
                    })
                }
                // The HDR layered stretch reaches as far as the picture does.
                StretchModel::LayeredHdr(params) => {
                    let mut params = *params;
                    params.hdr.headroom = headroom;
                    StretchModel::LayeredHdr(params)
                }
                // The plain layered stretch is drawn as the HDR one without
                // core compression: in an HDR picture it reaches into the
                // headroom, and outside one it rolls off to white at the
                // band's brightest, where its own curve would draw every
                // sample above the range's white as white. Outside an HDR
                // picture one that compresses star cores stays as it is:
                // the HDR stretch has no such compression.
                StretchModel::Layered(params)
                    if headroom > 0.0 || params.dynamic_range_compression <= 0.0 =>
                {
                    StretchModel::LayeredHdr(seiza_stretch::LayeredHdrParams {
                        layered: *params,
                        hdr: seiza_stretch::LayeredHdr {
                            headroom,
                            knee,
                            core_compression: 0.0,
                            ..Default::default()
                        },
                    })
                }
                other => other.clone(),
            };
            let config = StretchConfig {
                model,
                color_strategy: Default::default(),
                max_analysis_samples: ANALYSIS_SAMPLES,
            };
            // A masked stretch that is the band's first works up to the
            // band's brightest sample: its samples are divided by that
            // white in front of it.
            let masked_white = (at == 0 && matches!(config.model, StretchModel::Masked(_)))
                .then(|| self.masked_white());
            let plan = match (&seen, masked_white) {
                (None, Some(white)) => self
                    .masked_analysis(white)
                    .map_err(seiza_stretch::StretchError::Invalid)
                    .and_then(|analysis| config.resolve(&analysis)),
                (None, None) => config.resolve(&self.analysis),
                (Some(seen), _) => config.resolve_for(seen, 1),
            };
            let plan = match plan {
                Ok(plan) => plan,
                Err(error) => {
                    refused.push(error.to_string());
                    continue;
                }
            };
            let mut curve = plan.curves()[0];
            // Red, green and blue stretched together with a layered stretch
            // read their luminance, once the plane of it is done.
            let range = self.domain.input_range();
            let mut quarter = self.quarter.as_ref();
            let mut luminance = None;
            let mut average = None;
            if let (ResolvedCurve::Layered(_), Some(linked), 0) = (curve, &self.linked, at) {
                let key = |kind| DerivedKey {
                    kind,
                    bands: linked.bands.clone(),
                    states: linked.states.clone(),
                    range,
                };
                match (
                    planes(&key(DerivedKind::Luminance)),
                    config.resolve(&linked.analysis),
                ) {
                    (Some(channel), Ok(plan)) => {
                        curve = plan.curves()[0];
                        quarter = linked.quarter.as_ref();
                        luminance = Some(channel);
                    }
                    _ => missing.push(key(DerivedKind::Luminance)),
                }
                // In the sky each channel reads the mean of the three, so
                // the sky's noise stays neutral.
                average = planes(&key(DerivedKind::Average));
                if average.is_none() {
                    missing.push(key(DerivedKind::Average));
                }
            }
            // Red, green and blue stretched together with a masked stretch
            // follow their luminance too, so a bright star keeps its
            // color: the curve is resolved from the luminance over the
            // stretch's own range, maps the luminance, and each channel is
            // scaled as the luminance was. Until the plane of the
            // luminance is done, each channel is stretched by itself. In
            // the sky each follows the mean of the three, as under a
            // layered stretch.
            let mut followed = None;
            if let (ResolvedCurve::Masked(_), Some(linked), Some(white)) =
                (curve, &self.linked, masked_white)
            {
                let key = |kind| DerivedKey {
                    kind,
                    bands: linked.bands.clone(),
                    states: linked.states.clone(),
                    range,
                };
                let resolved = linked.masked_analysis(white).ok().and_then(|analysis| {
                    let plan = config.resolve(&analysis).ok()?;
                    // One sigma of the luminance's noise, from the median
                    // absolute deviation of its samples.
                    let statistics = analysis.linked_statistics();
                    let noise = 1.4826 * statistics.mad;
                    Some((plan.curves()[0], noise as f32, statistics.median as f32))
                });
                match (planes(&key(DerivedKind::Luminance)), resolved) {
                    (Some(channel), Some((of_luminance, noise, median))) => {
                        curve = of_luminance;
                        followed = Some((channel, noise, median));
                    }
                    _ => missing.push(key(DerivedKind::Luminance)),
                }
                average = planes(&key(DerivedKind::Average));
                if average.is_none() {
                    missing.push(key(DerivedKind::Average));
                }
            }
            // The tail of a masked stretch that is the band's first.
            // Nothing is above its white. In an HDR picture it continues
            // into the headroom above the knee, up to the peak at its
            // white; outside one it is drawn as it is.
            let masked_tail = |curve: ResolvedCurve| {
                (headroom > 0.0)
                    .then(|| {
                        seiza_stretch::HdrTail::resolve(
                            curve,
                            seiza_stretch::HdrTailParams {
                                headroom,
                                knee,
                                white: 1.0,
                                relax: seiza_stretch::HdrTailParams::default().relax,
                            },
                        )
                    })
                    .flatten()
            };
            // A layered stretch reads maps of the whole band, so it is
            // drawn as the first stage only.
            if let (ResolvedCurve::Layered(layered), Some(maps), 0) = (
                curve,
                self.layered_maps(&curve, quarter, luminance.is_some()),
                at,
            ) {
                // Star cores are measured against the fine blur of what the
                // stretch reads.
                let fine = layered.compresses_star_cores().then(|| {
                    let key = match (&self.linked, luminance) {
                        (Some(linked), Some(_)) => DerivedKey {
                            kind: DerivedKind::Fine,
                            bands: linked.bands.clone(),
                            states: linked.states.clone(),
                            range,
                        },
                        _ => DerivedKey {
                            kind: DerivedKind::Fine,
                            bands: vec![self.band],
                            states: vec![self.state],
                            range,
                        },
                    };
                    let channel = planes(&key);
                    if channel.is_none() {
                        missing.push(key);
                    }
                    channel
                });
                let stage = LayeredStage::new(layered, maps)
                    .with_guides(luminance, fine.flatten())
                    .with_average(average.filter(|_| luminance.is_some()));
                peak = stage.peak();
                transfer.extend([
                    TransferStage::Layered(stage),
                    TransferStage::Clamp {
                        low: 0.0,
                        high: peak,
                    },
                ]);
            } else if let (Some((luminance, noise, median)), Some(white)) = (followed, masked_white)
            {
                let stage = LuminanceCurveStage::new(curve, luminance)
                    .with_tail(masked_tail(curve))
                    .reading(1.0 / white, noise)
                    .with_average(average, median);
                peak = stage.peak();
                transfer.extend([
                    TransferStage::Scale(1.0 / white),
                    TransferStage::LuminanceCurve(stage),
                    TransferStage::Clamp {
                        low: 0.0,
                        high: peak,
                    },
                ]);
            } else if let Some(tail) = (at == 0)
                .then(|| match masked_white {
                    Some(_) => masked_tail(curve),
                    None => self.hdr_tail(curve, hdr, compressed_white),
                })
                .flatten()
            {
                if let Some(white) = masked_white {
                    transfer.push(TransferStage::Scale(1.0 / white));
                }
                // The first stretch continues above its knee up to the
                // band's brightest: into the headroom in an HDR picture,
                // and outside one as a roll-off to white. Without the tail
                // every sample above the range's white, the cores of the
                // stars, would be drawn as white.
                peak = tail.peak();
                transfer.extend([
                    TransferStage::TailedCurve { curve, tail },
                    TransferStage::Clamp {
                        low: 0.0,
                        high: peak,
                    },
                ]);
            } else if peak > 1.0 {
                // After an HDR stretch, a stretch shapes the range up to SDR
                // white and keeps what is above it.
                transfer.extend([
                    TransferStage::BelowWhite(curve),
                    TransferStage::Clamp {
                        low: 0.0,
                        high: peak,
                    },
                ]);
            } else {
                if let Some(white) = masked_white {
                    transfer.push(TransferStage::Scale(1.0 / white));
                }
                transfer.extend([TransferStage::Curve(curve), unit.clone()]);
            }
            if at + 1 < stages.len() {
                let mut next = seen.take().unwrap_or_else(|| self.unit.clone());
                let scale = masked_white.map_or(1.0, |white| 1.0 / white);
                let ready = curve.prepared(next.len());
                for sample in &mut next {
                    *sample = ready.map(*sample * scale).clamp(0.0, 1.0);
                }
                seen = Some(next);
            }
        }
        Transfer::of(transfer)
    }
}

/// A band's brightest sample and its sky, where its stretch range's black
/// is 0 and its white is 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeReach {
    pub brightest: f32,
    pub sky: f32,
}

/// What one band is drawn from at a place in the document's steps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BandState {
    /// The stored state drawn: 0 for the band as stacked, else one more
    /// than its place in the band's states.
    pub state: usize,
    /// How much of a background correction in that state is applied, from
    /// 0 to 1.
    pub background: f32,
    /// The group of inputs the band's first stretch is resolved with, as
    /// the document links them: bands with the same number are analysed as
    /// one set of samples. 0 for a band stretched on its own.
    pub link: u8,
}

impl BandState {
    /// The state without its link: what the band's samples are, whichever
    /// bands its stretch is resolved with. A plane made from the band's
    /// samples is kept under this, so linking a stretch leaves it valid.
    pub fn samples_state(self) -> Self {
        Self { link: 0, ..self }
    }
}

/// The bands of a document, as the canvas needs them: where each is in a
/// tile, samples to analyse for its stretch, and the tile channels that
/// hold it after each Linear step that changed it, when the store has
/// them.
#[derive(Clone, Default)]
pub struct Bands {
    /// The store the bands are in, for the planes worked out from it.
    pub store: Option<Arc<StoreTiles>>,
    /// The planes worked out from the store, and the tile channel each is
    /// drawn from: after the store's own.
    derived: Vec<(DerivedKey, usize)>,
    /// The ranges of Pixel math steps' results measured from these bands:
    /// shared by every copy of them, and empty again for bands read anew.
    pub math_ranges: crate::math_range::Ranges,
    /// Per band: the input's name, as PSF Guard's settings give it, such
    /// as `ha` or `red`.
    pub names: Vec<String>,
    /// Per band: the tile channel that holds it as stacked.
    pub tile_band: Vec<usize>,
    /// Per band: its stored states after the Linear steps that changed it,
    /// in the order they ran.
    pub steps: Vec<Vec<BandStep>>,
    /// Per band: samples of the band as stacked, then in each state.
    samples: Vec<Vec<Option<Vec<f32>>>>,
    /// Per band: the whole band as stacked, then in each state, at a
    /// quarter of the resolution, for layered stretches' maps.
    quarter: Vec<Vec<Option<Arc<Vec<f32>>>>>,
    /// The width and height of the quarter-resolution copies.
    quarter_size: (usize, usize),
    /// Per band: the value a canvas sample of 1 stands for.
    scales: Vec<f32>,
    /// Per tile channel: the value a canvas sample of 1 stands for.
    plane_scales: Vec<f32>,
    /// The groups of bands whose stretches are resolved together: the red,
    /// green and blue of each set of stacks once color calibration has
    /// balanced them, such as `red`, `green` and `blue` and the comet's
    /// `red.2`, `green.2` and `blue.2`. Empty otherwise.
    linked: Vec<Vec<usize>>,
    /// The bands the store holds already stretched for display, such as
    /// stars after the star stretch. They are drawn as they are.
    display: Vec<usize>,
    /// The largest rectangle every input covers, as x, y, width and height,
    /// which the store records when it is prepared.
    pub automatic_crop: Option<[u32; 4]>,
    /// The smallest rectangle that holds every pixel all inputs cover, as
    /// x, y, width and height. `None` for a store prepared before this was
    /// recorded, until it is measured
    /// (`psf_studio_core::prepare::measure_trimmed_crop`).
    pub trimmed_crop: Option<[u32; 4]>,
    /// What color calibration did when the store was prepared, in words.
    /// Empty when it was not asked for.
    pub calibration: String,
    pub(crate) rgb_comparison: Option<Arc<Vec<[u8; 6]>>>,
}

/// The rectangles a store measured, which a picture's crop can follow:
/// each as x, y, width and height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeasuredCrops {
    /// The largest rectangle every input covers: the crop **Auto**.
    pub automatic: Option<[u32; 4]>,
    /// The smallest rectangle that holds every pixel all inputs cover:
    /// the crop **Trimmed**.
    pub trimmed: Option<[u32; 4]>,
}

impl Bands {
    /// The rectangles the picture's crop can follow.
    pub fn crops(&self) -> MeasuredCrops {
        MeasuredCrops {
            automatic: self.automatic_crop,
            trimmed: self.trimmed_crop,
        }
    }
}

/// Whether a stored state is the result of `step`: by its id, or in a
/// store from before each step had a plane of its own, by what the step
/// does.
fn matches(key: StateKey, step: uuid::Uuid, background: bool) -> bool {
    match key {
        StateKey::Step(id) => id == step,
        StateKey::Tools => !background,
        StateKey::Background => background,
    }
}

/// Names for the bands of a store that records none: by how many it has.
fn names_for(count: usize) -> Vec<String> {
    let named: &[&str] = match count {
        1 => &["luminance"],
        3 => &["red", "green", "blue"],
        4 => &["luminance", "red", "green", "blue"],
        8 => &[
            "luminance",
            "red",
            "green",
            "blue",
            "ha",
            "oiii",
            "sii",
            "nii",
        ],
        _ => &[],
    };
    (0..count)
        .map(|band| {
            named
                .get(band)
                .map_or_else(|| format!("band {}", band + 1), |name| name.to_string())
        })
        .collect()
}

impl Bands {
    /// The bands of a document that is in no store: one tile channel per
    /// band, each with `samples` of it to analyse. The tiles go to the
    /// canvas as they are.
    pub fn of_samples(samples: Vec<Vec<f32>>) -> Bands {
        let count = samples.len();
        Bands {
            names: names_for(count),
            tile_band: (0..count).collect(),
            steps: vec![Vec::new(); count],
            samples: samples
                .into_iter()
                .map(|samples| vec![Some(samples)])
                .collect(),
            scales: vec![1.0; count],
            plane_scales: vec![1.0; count],
            ..Default::default()
        }
    }

    /// Reads what color calibration did when the store was prepared, from
    /// the record beside the store. When red, green and blue were
    /// calibrated, their stretches are resolved together from then on: a
    /// stretch of each channel on its own pulls each toward its own median
    /// and undoes the balance.
    fn read_calibration(&mut self, store: &Path) {
        // A record written for another store, as when a run replaced the
        // store and stopped before writing its record, is not read.
        let Some(record) = psf_studio_core::prepare::read_prepared_record(store) else {
            return;
        };
        self.automatic_crop = record["crop"].as_array().and_then(|values| {
            let value = |at: usize| Some(values.get(at)?.as_u64()? as u32);
            Some([value(0)?, value(1)?, value(2)?, value(3)?])
        });
        self.trimmed_crop = serde_json::from_value(record["trimmed_crop"].clone()).ok();
        self.display = record["display"]
            .as_array()
            .map(|planes| {
                planes
                    .iter()
                    .filter_map(|plane| self.band_of(plane.as_str()?))
                    .collect()
            })
            .unwrap_or_default();
        // The sets whose red, green and blue are balanced. A record from
        // before it listed them is of a store whose first set alone was
        // measured, with a comet set that took the first set's gains.
        let calibrated: Option<Vec<u32>> = record["calibrated_sets"].as_array().map(|sets| {
            sets.iter()
                .filter_map(|set| u32::try_from(set.as_u64()?).ok())
                .collect()
        });
        let has_comet = !record["comet"].is_null();
        self.rgb_comparison =
            serde_json::from_value::<Vec<[u8; 6]>>(record["rgb_comparison"].clone())
                .ok()
                .filter(|v| v.len() == 320 * 240)
                .map(Arc::new);
        let record = &record["calibration"];
        self.calibration = match record["status"].as_str() {
            Some("done") => {
                // Each calibrated set's red, green and blue share a range.
                // A set that was not calibrated, such as a further set with
                // too few stars to measure, keeps a range per channel.
                let mut numbers: Vec<u32> = self
                    .names
                    .iter()
                    .filter(|name| name.is_stack() && name.role() == "red")
                    .map(|name| name.role_and_number().1)
                    .filter(|number| match &calibrated {
                        Some(sets) => sets.contains(number),
                        None => *number <= 1 || has_comet,
                    })
                    .collect();
                numbers.sort_unstable();
                numbers.dedup();
                self.linked = numbers
                    .into_iter()
                    .filter_map(|number| {
                        ["red", "green", "blue"]
                            .iter()
                            .map(|role| self.band_of(&numbered(role, number)))
                            .collect::<Option<Vec<usize>>>()
                    })
                    .collect();
                let rgb = format!(
                    "Calibrated on {} Gaia{} stars{}",
                    record["stars"].as_u64().unwrap_or(0),
                    // A record names the release only when it is not DR3.
                    match record["gaia_release"].as_str() {
                        Some("dr4") => " DR4",
                        _ => "",
                    },
                    match record["with_spectra"].as_u64() {
                        Some(count) if count > 0 => {
                            format!(", {count} with their Gaia spectra")
                        }
                        _ => String::new(),
                    }
                );
                // Red, green and blue not converted into the picture's
                // space, as without a filter set: Studio lists the reason
                // as a problem.
                let rgb = match record["camera_channels"].as_str() {
                    Some(why) => format!("{rgb}. {CAMERA_COLORS}: {why}"),
                    None => rgb,
                };
                match (
                    line_words(&record["lines"]),
                    record["lines_skipped"].as_str(),
                ) {
                    (Some(lines), _) => format!("{rgb}. {lines}"),
                    (None, Some(why)) => format!("{rgb}. Narrowband not calibrated: {why}"),
                    (None, None) => rgb,
                }
            }
            Some("lines") => {
                let lines = line_words(record).unwrap_or_default();
                match record["rgb_skipped"].as_str() {
                    Some(why) => format!("{lines}. RGB not calibrated: {why}"),
                    None => lines,
                }
            }
            Some("skipped") => format!(
                "Not calibrated: {}",
                record["why"].as_str().unwrap_or("no reason given")
            ),
            _ => String::new(),
        };
    }

    /// Whether a band is already stretched for display.
    pub fn is_display(&self, band: usize) -> bool {
        self.display.contains(&band)
    }

    /// Whether the store holds the stars a tool took out of an input.
    pub fn has_stars(&self) -> bool {
        self.names.iter().any(|name| name.is_stars())
    }

    /// Whether red, green and blue were calibrated and share one stretch.
    pub fn is_calibrated(&self) -> bool {
        !self.linked.is_empty()
    }

    /// The bands resolved together with `band`, itself among them, or
    /// `band` alone when it is linked to none.
    fn linked_with(&self, band: usize) -> Vec<usize> {
        self.linked
            .iter()
            .find(|group| group.contains(&band))
            .cloned()
            .unwrap_or_else(|| vec![band])
    }

    /// The bands whose samples the first stretch of `band` is resolved
    /// from in `states`, itself among them: the group color calibration
    /// linked it in, else the bands the document links it with
    /// ([`BandState::link`]), else the band alone.
    fn resolved_with(&self, band: usize, states: &[BandState]) -> Vec<usize> {
        let calibrated = self.linked_with(band);
        let link = states.get(band).map_or(0, |state| state.link);
        if calibrated.len() > 1 || link == 0 {
            return calibrated;
        }
        (0..self.samples.len())
            .filter(|other| states.get(*other).is_some_and(|state| state.link == link))
            .filter(|other| self.linked_with(*other).len() == 1)
            .collect()
    }

    // No caller asks whether a document has no bands.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.tile_band.len()
    }

    /// The bands with each band's stretch analysed from `channels`, an even
    /// sample of every tile channel over the whole image, in place of the
    /// patches read when the store was opened.
    pub fn with_whole_samples(&self, channels: &[Vec<f32>]) -> Bands {
        let mut bands = self.clone();
        let plane = |channel: Option<usize>| channel.and_then(|at| channels.get(at).cloned());
        bands.samples = (0..bands.len())
            .map(|band| {
                std::iter::once(plane(Some(bands.tile_band[band])))
                    .chain(
                        bands.steps[band]
                            .iter()
                            .map(|step| plane(Some(step.channel))),
                    )
                    .collect()
            })
            .collect();
        bands
    }

    /// The bands with `planes` worked out from the store drawn after the
    /// store's channels, from `self` without any.
    pub fn with_derived(&self, planes: &[Arc<DerivedPlane>]) -> Bands {
        let mut bands = self.clone();
        let first = bands.plane_scales.len() - bands.derived.len();
        bands.plane_scales.truncate(first);
        bands.derived = planes
            .iter()
            .enumerate()
            .map(|(index, plane)| (plane.key.clone(), first + index))
            .collect();
        bands
            .plane_scales
            .extend(planes.iter().map(|plane| plane.scale));
        bands
    }

    /// The planes worked out from the store, and their tile channels.
    pub fn derived_planes(&self) -> Vec<(DerivedKey, usize)> {
        self.derived.clone()
    }

    /// Where a band's samples are read from in `state`, for a plane worked
    /// out from them.
    pub fn band_read(&self, band: usize, state: BandState) -> BandRead {
        let (plane, corrected) = self.planes(band, state);
        BandRead {
            plane,
            corrected: corrected
                .filter(|_| state.background > 0.0)
                .map(|channel| (channel, state.background)),
            scale: self.plane_scales.get(plane).copied().unwrap_or(1.0),
            display: self.is_display(band),
        }
    }

    /// Where each tile channel is on the GPU, as Seiza's compositor reads
    /// it: its layer in a tile, and the value a canvas sample of 1 stands
    /// for.
    #[cfg(feature = "gpu")]
    pub fn gpu_inputs(&self) -> Vec<seiza_compose::gpu::GpuInput> {
        self.plane_scales
            .iter()
            .enumerate()
            .map(|(layer, scale)| seiza_compose::gpu::GpuInput {
                layer,
                scale: *scale,
            })
            .collect()
    }

    /// The bands whose samples tile channel `channel` holds: the band
    /// stacked there or kept there after a step, or the bands a plane
    /// worked out from the store was made from.
    pub fn bands_in(&self, channel: usize) -> Vec<usize> {
        if let Some((key, _)) = self.derived.iter().find(|(_, at)| *at == channel) {
            return key.bands.clone();
        }
        (0..self.tile_band.len())
            .filter(|band| {
                self.tile_band[*band] == channel
                    || self.steps[*band].iter().any(|step| step.channel == channel)
            })
            .collect()
    }

    /// The tile channels a picture draws together, for Seiza's
    /// `Cover::EachLayer`: lists for each color the layers make, so a
    /// color is not drawn from only some of its stacks where one of them
    /// has no sample.
    ///
    /// `shown` are the tile channels the picture's visible layers show.
    /// The channels of one color's stacks, and of what tools made from
    /// them, are drawn together when the layers show at least two of the
    /// color's stacks: red, green and blue are one color and the narrowband
    /// lines another, each set of stacks on its own. A stack alone in its
    /// color, such as hydrogen added to red, green and blue, is in no list,
    /// and is drawn wherever it has samples. `lit` are the channels of
    /// layers that give the picture beneath their luminance: each is drawn
    /// together with every color.
    ///
    /// What a star removal took out of a stack, its stars and each part
    /// kept apart from them, has samples exactly where the stack has. So
    /// a color's channels are listed by what they are: the stacks in one
    /// list, their stars in another, their halos in a third. A list that
    /// lacks one of the color's stacks takes a channel of that stack from
    /// another list. Every layer is then drawn where every stack of its
    /// color has a sample, as one list of them all would have it, and a
    /// layer needs a sample of no more channels than the color has stacks
    /// and kinds: Seiza's GPU compositor checks at most eight for a layer.
    pub fn drawn_together(&self, shown: &[usize], lit: &[usize]) -> Vec<Vec<usize>> {
        use crate::studio_model::Made;
        // What a channel shows of a color: the stack's role, and what a
        // star removal took out of the stack, when it is that.
        struct Member<'a> {
            channel: usize,
            role: &'a str,
            taken_out: Option<Made>,
        }
        // Each color in the order its first layer is found.
        struct Shown<'a> {
            color: &'a str,
            set: u32,
            /// The color's stacks the layers show, by role.
            roles: Vec<&'a str>,
            members: Vec<Member<'a>>,
        }
        let mut colors: Vec<Shown> = Vec::new();
        for channel in shown {
            for band in self.bands_in(*channel) {
                let Some(name) = self.names.get(band) else {
                    continue;
                };
                let (role, set) = name.role_and_number();
                let Some((color, _)) = crate::studio_model::stack_groups()
                    .find(|(_, members)| members.contains(&role))
                else {
                    continue;
                };
                let at = colors
                    .iter()
                    .position(|known| known.color == color && known.set == set)
                    .unwrap_or_else(|| {
                        colors.push(Shown {
                            color,
                            set,
                            roles: Vec::new(),
                            members: Vec::new(),
                        });
                        colors.len() - 1
                    });
                if !colors[at].roles.contains(&role) {
                    colors[at].roles.push(role);
                }
                let taken_out = name
                    .made()
                    .map(|(_, made)| made)
                    .filter(|made| made.is_taken_out());
                let known = colors[at].members.iter().any(|member| {
                    member.channel == *channel
                        && member.role == role
                        && member.taken_out == taken_out
                });
                if !known {
                    colors[at].members.push(Member {
                        channel: *channel,
                        role,
                        taken_out,
                    });
                }
            }
        }
        let mut lists: Vec<Vec<usize>> = Vec::new();
        for color in colors.iter().filter(|color| color.roles.len() > 1) {
            // The kinds in the order found, the stacks themselves first.
            let mut kinds: Vec<Option<Made>> = vec![None];
            for member in &color.members {
                if !kinds.contains(&member.taken_out) {
                    kinds.push(member.taken_out);
                }
            }
            for kind in kinds {
                let own = || {
                    color
                        .members
                        .iter()
                        .filter(|member| member.taken_out == kind)
                };
                if own().next().is_none() {
                    continue;
                }
                let mut channels: Vec<usize> = own().map(|member| member.channel).collect();
                // A stack this kind lacks is stood for by a channel of
                // it: the stack itself when a layer shows it.
                for role in &color.roles {
                    if own().any(|member| member.role == *role) {
                        continue;
                    }
                    let of_role = || color.members.iter().filter(|member| member.role == *role);
                    let stand_in = of_role()
                        .find(|member| member.taken_out.is_none())
                        .or_else(|| of_role().next());
                    channels.extend(stand_in.map(|member| member.channel));
                }
                channels.extend(lit);
                channels.sort_unstable();
                channels.dedup();
                if !lists.contains(&channels) {
                    lists.push(channels);
                }
            }
        }
        lists
    }

    /// The band that holds an input, by the input's name.
    pub fn band_of(&self, channel: &str) -> Option<usize> {
        self.names.iter().position(|name| name == channel)
    }

    /// Whether the store holds a band after a step: by its id, or for a
    /// store prepared before each step had a plane of its own, a tool step
    /// or a background extraction of that band.
    pub fn has_step(&self, band: usize, step: uuid::Uuid, background: bool) -> bool {
        self.steps.get(band).is_some_and(|steps| {
            steps
                .iter()
                .any(|stored| matches(stored.key, step, background))
        })
    }

    /// Whether any band of the store holds its state after a step.
    pub fn has_step_anywhere(&self, step: uuid::Uuid, background: bool) -> bool {
        (0..self.len()).any(|band| self.has_step(band, step, background))
    }

    /// What a band is drawn from after the Linear steps a view reached,
    /// in order, each with its strength when it is a background
    /// extraction: the stored state after the last of them, and the steps
    /// the store holds no state of in this order, which a run would add.
    ///
    /// The steps are matched with the store's states in turn. A state
    /// holds every step before it as the store ran them, so after the
    /// first step that differs, such as a step moved or added since, no
    /// later state stands for the document, and the band is drawn after
    /// the last that matched. In a store from before each step had a plane,
    /// the one tools state stands for every tool step in a row.
    pub fn state_after(
        &self,
        band: usize,
        reached: &[(uuid::Uuid, Option<f32>)],
    ) -> (BandState, Vec<uuid::Uuid>) {
        let steps = self.steps.get(band).map_or(&[][..], Vec::as_slice);
        let mut state = BandState::default();
        let mut missing = Vec::new();
        for (step, strength) in reached {
            let background = strength.is_some();
            if !missing.is_empty() {
                missing.push(*step);
                continue;
            }
            let previous = state.state.checked_sub(1).map(|at| steps[at].key);
            if previous == Some(StateKey::Tools) && !background {
                continue;
            }
            match steps.get(state.state) {
                Some(stored) if matches(stored.key, *step, background) => {
                    state = BandState {
                        state: state.state + 1,
                        link: state.link,
                        background: if stored.correction {
                            strength.unwrap_or(1.0)
                        } else {
                            0.0
                        },
                    };
                }
                _ => missing.push(*step),
            }
        }
        (state, missing)
    }

    /// The tile channel a band is drawn from in `state`, and the channel to
    /// blend into it by the state's background strength, if the state is a
    /// background correction.
    pub fn planes(&self, band: usize, state: BandState) -> (usize, Option<usize>) {
        let (base, blended) = self.states_drawn(band, state);
        let channel = |index: usize| match index.checked_sub(1) {
            None => Some(self.tile_band[band]),
            Some(at) => self.steps.get(band)?.get(at).map(|step| step.channel),
        };
        (
            channel(base).unwrap_or(self.tile_band[band]),
            blended.and_then(channel),
        )
    }

    /// Which of a band's stored states a view in `state` draws, as an index
    /// of its samples (0 as stacked), and the state blended into it by the
    /// background's strength: a correction is blended into the state
    /// before it.
    fn states_drawn(&self, band: usize, state: BandState) -> (usize, Option<usize>) {
        let steps = self.steps.get(band).map_or(&[][..], Vec::as_slice);
        match state.state.checked_sub(1).and_then(|at| steps.get(at)) {
            None => (0, None),
            Some(step) if step.correction => (state.state - 1, Some(state.state)),
            Some(_) => (state.state, None),
        }
    }

    /// The width and height of the bands at a quarter of the resolution.
    pub fn quarter_size(&self) -> (usize, usize) {
        self.quarter_size
    }

    /// The whole band at a quarter of the resolution in the state given
    /// for it, as the samples of its stretch analysis are.
    pub fn quarter_in(&self, band: usize, states: &[BandState]) -> Option<Vec<f32>> {
        let copies = self.quarter.get(band)?;
        let state = states.get(band).copied().unwrap_or_default();
        let (base, blended) = self.states_drawn(band, state);
        let base = copies.get(base)?.as_ref().or(copies.first()?.as_ref())?;
        Some(match blended.and_then(|at| copies.get(at)?.as_ref()) {
            Some(after) if state.background > 0.0 => base
                .iter()
                .zip(after.iter())
                .map(|(a, b)| a + (b - a) * state.background)
                .collect(),
            _ => base.to_vec(),
        })
    }

    /// The band's brightest sample as its first stretch reads it, where the
    /// stretch range's white is 1: how far a stretch's own white point must
    /// reach to take in the brightest of the band, such as a comet's head
    /// far above a range set by the sky. `states` is the state each band's
    /// stretch reads ([`crate::scene::stretched_states`]): the range is the
    /// one [`Self::stretches`] resolves for those states. Bands stretched
    /// together share the range and the brightest. `None` for a band the
    /// store does not hold.
    pub fn brightest_in_range(&self, band: usize, states: &[BandState]) -> Option<f32> {
        self.range_reach(band, states).map(|reach| reach.brightest)
    }

    /// The band's brightest sample and its sky, the median of its samples,
    /// as its first stretch reads them in `states`: where the stretch
    /// range's black is 0 and its white is 1.
    pub fn range_reach(&self, band: usize, states: &[BandState]) -> Option<RangeReach> {
        let together = self.resolved_with(band, states);
        let mut finite: Vec<f32> = together
            .iter()
            .flat_map(|band| self.samples_in(*band, states))
            .filter(|sample| sample.is_finite())
            .collect();
        if finite.is_empty() {
            return None;
        }
        let domain = SampleDomain::PhysicalLinear {
            normalization: SampleNormalization::default(),
        }
        .resolve(&finite, 1)
        .ok()?;
        let middle = finite.len() / 2;
        let (_, median, _) = finite.select_nth_unstable_by(middle, f32::total_cmp);
        let median = *median;
        let brightest = together
            .iter()
            .filter_map(|band| self.scales.get(*band).copied())
            .reduce(f32::max)?;
        let unit = domain.apply(&[brightest, median], 1).ok()?;
        let reach = RangeReach {
            brightest: unit[0],
            sky: unit[1],
        };
        (reach.brightest.is_finite() && reach.sky.is_finite()).then_some(reach)
    }

    /// The samples a band's stretch is analysed from in the state given
    /// for it: as stacked with no state given, and a background correction
    /// blended in by its strength.
    fn samples_in(&self, band: usize, states: &[BandState]) -> Vec<f32> {
        let Some(copies) = self.samples.get(band) else {
            return Vec::new();
        };
        let state = states.get(band).copied().unwrap_or_default();
        let (base, blended) = self.states_drawn(band, state);
        let base = copies
            .get(base)
            .and_then(|copy| copy.as_deref())
            .or(copies.first().and_then(|copy| copy.as_deref()))
            .unwrap_or(&[]);
        match blended.and_then(|at| copies.get(at)?.as_ref()) {
            Some(after) if state.background > 0.0 => base
                .iter()
                .zip(after)
                .map(|(a, b)| a + (b - a) * state.background)
                .collect(),
            _ => base.to_vec(),
        }
    }

    /// Each band's stretch analysis in the state given for it: the
    /// analysis of the samples the stretch is applied to. A band with no
    /// state given is as stacked.
    ///
    /// The bands in `linked` are analysed as one set of samples, so one
    /// stretch serves them all and their balance is kept.
    pub fn stretches(&self, states: &[BandState]) -> Result<Vec<BandStretch>, String> {
        let samples: Vec<Vec<f32>> = (0..self.samples.len())
            .map(|band| self.samples_in(band, states))
            .collect();
        let state_of = |band: usize| states.get(band).copied().unwrap_or_default();
        // Each linked group's samples together, the one analysis they share,
        // and their luminance in the range they share, for a layered
        // stretch.
        let mut groups: Vec<LinkedGroup> = Vec::new();
        // The groups the document links come after the calibrated ones. A
        // band color calibration linked stays in that group.
        let mut by_link: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
        for band in 0..self.samples.len() {
            let link = state_of(band).link;
            if link != 0 && !self.linked.iter().any(|group| group.contains(&band)) {
                by_link.entry(link).or_default().push(band);
            }
        }
        let document_linked: Vec<Vec<usize>> = by_link
            .into_values()
            .filter(|group| group.len() >= 2)
            .collect();
        // The level of each band's sky, as its samples are in the image.
        let skies: Vec<Option<f64>> = (0..self.samples.len())
            .into_par_iter()
            .map(|band| {
                let quarter = self.quarter_in(band, states)?;
                seiza_stretch::sky_level(&quarter, self.quarter_size.0)
            })
            .collect();
        let calibrated = self.linked.len();
        for (at, group) in self.linked.iter().chain(&document_linked).enumerate() {
            let together: Vec<f32> = group
                .iter()
                .flat_map(|band| samples[*band].iter().copied())
                .collect();
            if together.is_empty() {
                continue;
            }
            let shared = BandStretch::analyse(&together)?;
            // Calibrated red, green and blue also share a luminance, which
            // a layered and a masked stretch follow. Inputs the document
            // links are no color image, so each keeps its own.
            let luminance = match group.as_slice() {
                [red, green, blue] if at < calibrated => {
                    let luminance = |channels: [&[f32]; 3]| -> Vec<f32> {
                        let count = channels.iter().map(|plane| plane.len()).min().unwrap_or(0);
                        (0..count)
                            .map(|at| {
                                seiza_stretch::rgb_luminance(
                                    channels[0][at],
                                    channels[1][at],
                                    channels[2][at],
                                )
                            })
                            .collect()
                    };
                    let sampled = luminance([&samples[*red], &samples[*green], &samples[*blue]]);
                    let finite: Vec<f32> =
                        sampled.iter().copied().filter(|v| v.is_finite()).collect();
                    let unit = shared
                        .domain
                        .apply(&finite, 1)
                        .map_err(|error| error.to_string())?;
                    let analysis = StretchAnalysis::analyze(&unit, 1, ANALYSIS_SAMPLES)
                        .map_err(|error| error.to_string())?;
                    let quarters: Option<Vec<Vec<f32>>> = [*red, *green, *blue]
                        .iter()
                        .map(|band| self.quarter_in(*band, states))
                        .collect();
                    let brightest = |samples: &[f32]| {
                        shared
                            .domain
                            .apply(samples, 1)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|sample| sample.is_finite())
                            .fold(0.0_f32, f32::max)
                    };
                    let brightest = quarters
                        .iter()
                        .flatten()
                        .map(|plane| brightest(plane))
                        .fold(brightest(&together), f32::max);
                    let mut sky = None;
                    let quarter = quarters.and_then(|planes| {
                        let physical = luminance([&planes[0], &planes[1], &planes[2]]);
                        let unit = shared.domain.apply(&physical, 1).ok()?;
                        let (width, height) = self.quarter_size;
                        sky = seiza_stretch::sky_level(&physical, width)
                            .and_then(|level| shared.in_range(level));
                        Some(Arc::new((unit, width, height)))
                    });
                    let analysis = analysis.with_sky(sky);
                    Some(Arc::new(LinkedLuminance {
                        reads: group
                            .iter()
                            .map(|&b| self.band_read(b, state_of(b)))
                            .collect(),
                        bands: vec![*red, *green, *blue],
                        states: [*red, *green, *blue]
                            .map(|band| state_of(band).samples_state())
                            .to_vec(),
                        analysis,
                        unit,
                        quarter,
                        brightest,
                        masked: Mutex::new(None),
                    }))
                }
                _ => None,
            };
            groups.push((group, together, luminance));
        }
        samples
            .iter()
            .enumerate()
            .map(|(band, own)| {
                let group = groups.iter().find(|(group, _, _)| group.contains(&band));
                let mut stretch = match group {
                    Some((_, together, luminance)) => {
                        let mut stretch = BandStretch::analyse(together)?;
                        stretch.linked = luminance.clone();
                        stretch
                    }
                    None => BandStretch::analyse(own)?,
                };
                stretch.display = self.display.contains(&band);
                stretch.band = band;
                stretch.state = state_of(band).samples_state();
                stretch.source = self
                    .store
                    .as_ref()
                    .map(|store| (store.clone(), self.band_read(band, stretch.state)));
                if let Some(quarter) = self.quarter_in(band, states) {
                    let (width, height) = self.quarter_size;
                    stretch.set_quarter(&quarter, width, height);
                }
                // Bands stretched together share one sky, the darkest of
                // theirs, so they keep one stretch.
                let sky = match group {
                    Some((group, _, _)) => group
                        .iter()
                        .filter_map(|band| skies[*band])
                        .reduce(f64::min),
                    None => skies[band],
                };
                stretch.set_sky(sky.and_then(|level| stretch.in_range(level)));
                stretch.brightest = group
                    .map_or_else(|| vec![band], |(group, _, _)| group.to_vec())
                    .iter()
                    .filter_map(|band| self.scales.get(*band).copied())
                    .reduce(f32::max);
                Ok(stretch)
            })
            .collect()
    }
}

impl StoreTiles {
    pub fn open(path: &Path) -> Result<Self, StudioError> {
        let store = TileStore::open(path)?;
        let shape = store.shape();
        let levels = (0..store.levels())
            .map(|level| store.level(level))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            sources: None,
            gaia: Default::default(),
            highlights: Default::default(),
            highlights_soon: Default::default(),
            pyramid: Pyramid {
                width: shape.width as u32,
                height: shape.height as u32,
                levels: store.levels(),
            },
            bands: shape.channels,
            names: store.channel_names().to_vec(),
            levels,
            scales: vec![1.0; shape.channels],
            display: Vec::new(),
            states: BTreeMap::new(),
        })
    }

    /// Reads the Gaia photometry catalog from `gaia` in place of Seiza's
    /// standard places.
    pub fn read_gaia_from(&mut self, gaia: psf_studio_core::calibration::GaiaSource) {
        self.gaia = gaia;
    }

    /// The Gaia stars on the picture, each at its pixel: see
    /// [`psf_studio_core::calibration::catalog_stars`].
    pub fn catalog_stars(&self) -> Result<Vec<seiza_compose::ColorReferenceStar>, String> {
        let sources = self
            .sources
            .as_deref()
            .ok_or("the store has no sources folder")?;
        psf_studio_core::calibration::catalog_stars(
            sources,
            self.pyramid.width as usize,
            self.pyramid.height as usize,
            &self.gaia,
        )
    }

    /// An even sample of every channel over the whole image at full
    /// resolution: every so many pixels in reading order, about
    /// `WHOLE_SAMPLES` of each channel. What a band's stretch is resolved
    /// from once it is read, in place of the patches. With `covered`, the
    /// region every input covers as x, y, width and height, the empty edges
    /// registration leaves are not sampled.
    pub fn whole_samples(
        &self,
        covered: Option<[u32; 4]>,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<Vec<Vec<f32>>, String> {
        let level = self.full_level().ok_or("the store has no levels")?;
        let shape = level.shape();
        let [left, top, wide, high] = covered
            .map(|[x, y, width, height]| [x as usize, y as usize, width as usize, height as usize])
            .unwrap_or([0, 0, shape.width, shape.height]);
        let right = (left + wide).min(shape.width);
        let bottom = (top + high).min(shape.height);
        let inside = |pixel: usize, y: usize| {
            let (x, y) = (pixel % shape.width, y + pixel / shape.width);
            x >= left && x < right && y >= top && y < bottom
        };
        let pixels = (right.saturating_sub(left) * bottom.saturating_sub(top)).max(1);
        // Odd, so the sample does not fall on one column of a pattern.
        let stride = (pixels / WHOLE_SAMPLES).max(1) | 1;
        let mut channels = vec![Vec::with_capacity(pixels / stride + 1); self.bands];
        let strip = 256.min(shape.height.max(1));
        let mut y = 0;
        while y < shape.height {
            if stop() {
                return Err(crate::render::STOPPED.to_string());
            }
            let rows = strip.min(shape.height - y);
            let samples = level
                .read(Region::new(0, y, shape.width, rows))
                .map_err(|error| error.to_string())?;
            let first = y * shape.width;
            let start = (stride - first % stride) % stride;
            for pixel in (start..shape.width * rows).step_by(stride) {
                if !inside(pixel, y) {
                    continue;
                }
                for (channel, plane) in channels.iter_mut().enumerate() {
                    plane.push(samples[pixel * self.bands + channel]);
                }
            }
            y += rows;
        }
        Ok(channels)
    }

    /// Has an HDR layered stretch's white measured on a thread of its own:
    /// a stretch that asks for a white not yet measured is drawn with the
    /// white of its maps, and [`Self::highlights_measured`] counts up when
    /// the measure ends, so a canvas can resolve its stretches again. For
    /// a canvas a person works at. Without it, as a render needs, the
    /// stretch waits for the measure.
    pub fn measure_highlights_soon(&self) {
        self.highlights_soon
            .store(true, std::sync::atomic::Ordering::Release);
    }

    fn measures_highlights_soon(&self) -> bool {
        self.highlights_soon
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// How many background measures of a white have ended.
    pub fn highlights_measured(&self) -> u64 {
        self.highlights.ended()
    }

    /// Whether a background measure of a white is under way.
    pub fn measuring_highlights(&self) -> bool {
        self.highlights.scanning()
    }

    /// The store's full-resolution level.
    pub fn full_level(&self) -> Option<&crate::studio_model::StoreLevel> {
        self.levels.first()
    }

    /// Every channel of the whole image at a quarter of the resolution, and
    /// its width and height: the store's level of that size, whose pixels
    /// are means of the image's, or the image reduced here when the store
    /// has no such level.
    fn quarter(&self) -> Result<Quarter, String> {
        let (level, reduce) = match self.levels.get(2) {
            Some(level) => (level, false),
            None => (&self.levels[0], true),
        };
        let shape = level.shape();
        let mut channels = vec![Vec::with_capacity(shape.width * shape.height); self.bands];
        let strip = 256.min(shape.height.max(1));
        let mut y = 0;
        while y < shape.height {
            let rows = strip.min(shape.height - y);
            let samples = level
                .read(Region::new(0, y, shape.width, rows))
                .map_err(|error| error.to_string())?;
            for (index, sample) in samples.iter().enumerate() {
                channels[index % self.bands].push(*sample);
            }
            y += rows;
        }
        if !reduce {
            return Ok((
                channels.into_iter().map(Arc::new).collect(),
                (shape.width, shape.height),
            ));
        }
        let mut size = (0, 0);
        let reduced = channels
            .iter()
            .map(|plane| {
                let (reduced, width, height) =
                    seiza_stretch::reduce_luminance(plane, shape.width, shape.height);
                size = (width, height);
                Arc::new(reduced)
            })
            .collect();
        Ok((reduced, size))
    }

    /// Reads samples of each band for its stretch, from patches of the
    /// image at full resolution spread across it, and sets the scale the
    /// canvas's samples are divided by.
    ///
    /// Patches, not a reduced level: a reduced level's samples are means, so
    /// its noise is lower than the image's and a stretch resolved from it
    /// would clip the shadows in the wrong place.
    ///
    /// A channel named as another's background-corrected twin is not a band
    /// of its own. It and its twin get one scale, so the canvas can blend
    /// their samples.
    pub fn analyse(&mut self) -> Result<Bands, String> {
        let level = &self.levels[0];
        let shape = level.shape();
        let patch = 128.min(shape.width).min(shape.height);
        let mut channels = vec![Vec::new(); self.bands];
        for row in 0..8 {
            for column in 0..8 {
                let x = (shape.width - patch) * column / 7;
                let y = (shape.height - patch) * row / 7;
                let samples = level
                    .read(Region::new(x, y, patch, patch))
                    .map_err(|error| error.to_string())?;
                for (index, sample) in samples.iter().enumerate() {
                    channels[index % self.bands].push(*sample);
                }
            }
        }
        // The whole image at a quarter of the resolution, each channel's
        // own: what layered stretches measure their maps from, and where a
        // small bright object the patches miss is found.
        let (quarter, quarter_size) = self.quarter()?;
        let largest_of = |channel: usize| {
            let brightest = quarter.get(channel).map_or(f32::MIN_POSITIVE, |plane| {
                plane
                    .iter()
                    .copied()
                    .filter(|sample| sample.is_finite())
                    .fold(f32::MIN_POSITIVE, f32::max)
            });
            channels[channel]
                .iter()
                .copied()
                .filter(|sample| sample.is_finite())
                .fold(brightest * QUARTER_MARGIN, f32::max)
        };
        // A channel named after another with a suffix holds that channel
        // in another state, and is not a band of its own.
        let named = |name: String| self.names.iter().position(|other| *other == name);
        // The stars a tool took out of a channel are an input of their own.
        let is_band = |channel: usize| self.names.get(channel).is_none_or(|name| name.is_input());
        let mut bands = Bands::default();
        for channel in (0..self.bands).filter(|channel| is_band(*channel)) {
            let name = self.names.get(channel).cloned();
            let steps: Vec<BandStep> = name
                .as_ref()
                .and_then(|name| self.states.get(name))
                .into_iter()
                .flatten()
                .filter_map(|(key, plane, correction)| {
                    Some(BandStep {
                        key: *key,
                        channel: named(plane.clone())?,
                        correction: *correction,
                    })
                })
                .collect();
            let planes: Vec<usize> = std::iter::once(channel)
                .chain(steps.iter().map(|step| step.channel))
                .collect();
            // The band's channels share one scale, so the canvas can blend
            // their samples.
            let scale = planes
                .iter()
                .copied()
                .map(largest_of)
                .fold(f32::MIN_POSITIVE, f32::max);
            // The stars a tool took out of an input take the input's scale,
            // so one stretch serves both. So does each part the tool kept
            // apart from the stars.
            let scale = name
                .as_deref()
                .and_then(|name| name.taken_out_of())
                .and_then(|input| bands.names.iter().position(|other| other == input))
                .map_or(scale, |input| bands.scales[input]);
            // A plane stretched for display is drawn as it is, up to the
            // brightest an HDR stretch can make it.
            let scale = if name
                .as_ref()
                .is_some_and(|name| self.display.contains(name))
            {
                display_scale()
            } else {
                scale
            };
            for plane in &planes {
                self.scales[*plane] = scale;
            }
            bands.tile_band.push(channel);
            bands.names.push(name.unwrap_or_default());
            bands.steps.push(steps);
            bands.scales.push(scale);
            bands.samples.push(
                planes
                    .iter()
                    .map(|plane| Some(channels[*plane].clone()))
                    .collect(),
            );
            bands.quarter.push(
                planes
                    .iter()
                    .map(|plane| quarter.get(*plane).cloned())
                    .collect(),
            );
        }
        // A channel that is no band and no band's other state, such as the
        // stars a tool took out, keeps a scale of its own.
        for channel in 0..self.bands {
            let display = self
                .names
                .get(channel)
                .is_some_and(|name| self.display.contains(name));
            if display {
                self.scales[channel] = display_scale();
            } else if !is_band(channel) && self.scales[channel] == 1.0 {
                self.scales[channel] = largest_of(channel);
            }
        }
        if self.names.is_empty() {
            bands.names = names_for(bands.len());
        }
        bands.plane_scales = self.scales.clone();
        bands.quarter_size = quarter_size;
        Ok(bands)
    }
}

/// The number that tells band `band` of the store at `store` from any
/// other band alive: see [`TileSource::band_ids`]. A store is held in an
/// `Arc`, so where it is tells it from every other store alive. The band
/// goes in the bits an address leaves unused, so the number is never a
/// plane's, which is its own address.
pub fn store_band_id(store: *const StoreTiles, band: usize) -> u64 {
    (store as usize as u64) ^ ((band as u64 + 1) << 48)
}

impl TileSource for StoreTiles {
    fn pyramid(&self) -> Pyramid {
        self.pyramid
    }

    fn bands(&self) -> usize {
        self.bands
    }

    fn band_ids(&self) -> Vec<u64> {
        (0..self.bands)
            .map(|band| store_band_id(self, band))
            .collect()
    }

    fn tile(&self, key: TileKey) -> Vec<u16> {
        self.tile_float(key).into_iter().map(half_bits).collect()
    }

    fn tile_float(&self, key: TileKey) -> Vec<f32> {
        let tile = TILE as usize;
        let plane = tile * tile;
        let mut out = vec![0.0_f32; plane * self.bands];
        let Some(level) = self.levels.get(key.level as usize) else {
            return out;
        };
        let shape = level.shape();
        let (x0, y0) = (key.x as usize * tile, key.y as usize * tile);
        if x0 >= shape.width || y0 >= shape.height {
            return out;
        }
        let region = Region::new(
            x0,
            y0,
            tile.min(shape.width - x0),
            tile.min(shape.height - y0),
        );
        // A tile that cannot be read stays black; the canvas has no way to
        // show an error for one tile yet.
        let Ok(samples) = level.read(region) else {
            return out;
        };
        for (index, sample) in samples.iter().enumerate() {
            let (pixel, band) = (index / self.bands, index % self.bands);
            let (x, y) = (pixel % region.width, pixel / region.width);
            // A missing sample is marked, so Seiza leaves out the layers
            // that need it.
            let value = if sample.is_finite() {
                (*sample / self.scales[band]).clamp(0.0, 1.0)
            } else {
                crate::tiles::NO_SAMPLE
            };
            out[band * plane + y * tile + x] = value;
        }
        out
    }
}

/// A float as half-float bits.
fn half_bits(value: f32) -> u16 {
    half::f16::from_f32(value).to_bits()
}

/// A store opened for the canvas, with its bands analysed and the scales
/// its channels are divided by.
pub fn open_store(path: &Path) -> Result<(StoreTiles, Bands), String> {
    let mut store = StoreTiles::open(path).map_err(|error| error.to_string())?;
    store.sources = Some(psf_studio_core::tools::host::sources_folder(path));
    let record = psf_studio_core::prepare::read_prepared_record(path).unwrap_or_default();
    // The planes already stretched for display keep a scale of 1.
    store.display = record["display"]
        .as_array()
        .map(|planes| {
            planes
                .iter()
                .filter_map(|plane| Some(plane.as_str()?.to_string()))
                .collect()
        })
        .unwrap_or_default();
    store.states = record_states(&record, &store.names);
    let mut bands = store.analyse()?;
    bands.read_calibration(path);
    Ok((store, bands))
}

/// A store's full-resolution samples as Seiza's compositor reads them for
/// an export: each tile channel an input, kept within what the canvas's
/// tiles hold (0 to the channel's scale), with a missing sample as 0, so
/// the export is the picture the canvas shows.
pub struct StoreSource {
    store: Arc<StoreTiles>,
    /// Planes worked out from the store, read after its own channels.
    planes: Vec<Arc<DerivedPlane>>,
    /// The regions read lately, all channels interleaved: a tile reads each
    /// of its inputs over the same region in turn, so a couple per thread
    /// that renders tiles is enough. Each is a tile and its margin in every
    /// channel, tens of megabytes.
    recent: Mutex<VecDeque<(ReferenceRegion, Arc<Vec<f32>>)>>,
}

impl StoreSource {
    pub fn new(store: StoreTiles) -> Self {
        Self::of(Arc::new(store))
    }

    /// The source of a store that is read elsewhere too, as a render of a
    /// document reads it for its planes and its picture.
    pub fn of(store: Arc<StoreTiles>) -> Self {
        Self {
            store,
            planes: Vec::new(),
            recent: Mutex::new(VecDeque::new()),
        }
    }

    /// The source with `planes` worked out from the store as inputs after
    /// its channels, as the canvas draws them.
    pub fn with_planes(self, planes: Vec<Arc<DerivedPlane>>) -> Self {
        Self { planes, ..self }
    }

    fn region(&self, rect: ReferenceRegion) -> Result<Arc<Vec<f32>>, seiza_compose::Error> {
        let known = |recent: &VecDeque<(ReferenceRegion, Arc<Vec<f32>>)>| {
            recent
                .iter()
                .find(|(at, _)| *at == rect)
                .map(|(_, samples)| samples.clone())
        };
        if let Some(samples) = known(&self.recent.lock().expect("recent regions")) {
            return Ok(samples);
        }
        let level =
            self.store.levels.first().ok_or_else(|| {
                seiza_compose::Error::Color("the store has no levels".to_string())
            })?;
        let samples = Arc::new(
            level
                .read(Region::new(rect.x, rect.y, rect.width, rect.height))
                .map_err(|error| seiza_compose::Error::Color(error.to_string()))?,
        );
        let mut recent = self.recent.lock().expect("recent regions");
        recent.push_front((rect, samples.clone()));
        let kept = 2 * std::thread::available_parallelism().map_or(8, |count| count.get());
        recent.truncate(kept);
        Ok(samples)
    }
}

impl seiza_compose::render::Source for StoreSource {
    fn size(&self) -> (usize, usize) {
        (
            self.store.pyramid.width as usize,
            self.store.pyramid.height as usize,
        )
    }

    fn read(&self, input: usize, rect: ReferenceRegion) -> Result<Vec<f32>, seiza_compose::Error> {
        let bands = self.store.bands;
        if input >= bands {
            return self
                .planes
                .get(input - bands)
                .map(|plane| plane.read(rect))
                .ok_or_else(|| {
                    seiza_compose::Error::Color(format!("the store has no channel {input}"))
                });
        }
        let scale = self.store.scales[input];
        let samples = self.region(rect)?;
        Ok(samples
            .iter()
            .skip(input)
            .step_by(bands)
            // A missing sample stays missing: Seiza leaves out the layers
            // that need it ([`Bands::drawn_together`]).
            .map(|sample| {
                if sample.is_finite() {
                    sample.clamp(0.0, scale)
                } else {
                    f32::NAN
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stacks_of_a_color_that_layers_show_are_drawn_together() {
        // Luminance, red, green, blue, Ha, OIII, SII and NII, a tile
        // channel each.
        let mut bands = Bands::of_samples(vec![vec![0.0]; 8]);
        // Red, green and blue make a color. Hydrogen added to them is
        // alone in its color, and in no list.
        assert_eq!(bands.drawn_together(&[1, 2, 3, 4], &[]), [vec![1, 2, 3]]);
        // Two lines make a color as well, apart from the first.
        assert_eq!(
            bands.drawn_together(&[3, 4, 2, 5, 1], &[]),
            [vec![1, 2, 3], vec![4, 5]]
        );
        // A stack no layer shows is in no list.
        assert_eq!(bands.drawn_together(&[1, 2], &[]), [vec![1, 2]]);
        assert!(bands.drawn_together(&[1, 4, 0], &[]).is_empty());
        // A layer that gives its luminance is drawn together with each
        // color, and with nothing when there is none.
        assert_eq!(
            bands.drawn_together(&[0, 1, 2, 3, 4, 5], &[0]),
            [vec![0, 1, 2, 3], vec![0, 4, 5]]
        );
        assert!(bands.drawn_together(&[0, 1], &[0]).is_empty());
        // A band's state after a step is the band, and what a tool made
        // from a stack is of the stack's color.
        bands.steps[1] = vec![BandStep {
            key: StateKey::Step(uuid::Uuid::new_v4()),
            channel: 8,
            correction: false,
        }];
        assert_eq!(bands.drawn_together(&[8, 2, 3], &[]), [vec![2, 3, 8]]);
        bands.names[7] = "green@stars".to_string();
        assert_eq!(bands.drawn_together(&[1, 7], &[]), [vec![1, 7]]);
        // What a star removal took out has samples where its stack has,
        // so each kind is a list of its own, and no layer needs every
        // channel of the color. A list that lacks a stack takes the stack
        // itself.
        let mut removed = Bands::of_samples(vec![vec![0.0]; 12]);
        for (band, name) in [
            "sii",
            "ha",
            "oiii",
            "sii@stars",
            "ha@stars",
            "oiii@stars",
            "sii@halos",
            "ha@halos",
            "oiii@halos",
            "ha@galaxies",
            "luminance",
            "ha@line",
        ]
        .into_iter()
        .enumerate()
        {
            removed.names[band] = name.to_string();
        }
        assert_eq!(
            removed.drawn_together(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], &[10]),
            [
                vec![0, 1, 2, 10],
                vec![3, 4, 5, 10],
                vec![6, 7, 8, 10],
                vec![0, 2, 9, 10]
            ]
        );
        // The stars of every stack with no stack shown are one list, and
        // a line with its continuum subtracted is listed with the stacks,
        // because it can lack samples its stack has.
        assert_eq!(removed.drawn_together(&[5, 3, 4], &[]), [vec![3, 4, 5]]);
        assert_eq!(removed.drawn_together(&[0, 2, 11], &[]), [vec![0, 2, 11]]);
        assert_eq!(
            removed.drawn_together(&[0, 4, 11], &[]),
            [vec![0, 11], vec![0, 4]]
        );
        // A second set of stacks is a color of its own.
        bands.names[4] = "red.2".to_string();
        bands.names[5] = "blue.2".to_string();
        assert_eq!(
            bands.drawn_together(&[1, 2, 4, 5], &[]),
            [vec![1, 2], vec![4, 5]]
        );
    }

    #[test]
    fn a_band_is_drawn_after_the_last_step_the_store_holds() {
        let [sharpen, background, noise, missing] = [(); 4].map(|_| uuid::Uuid::new_v4());
        // One band: stacked in channel 0, sharpened in 1, its background
        // corrected in full in 2, then its noise reduced in 3.
        let step = |key, channel, correction| BandStep {
            key: StateKey::Step(key),
            channel,
            correction,
        };
        let bands = Bands {
            tile_band: vec![0],
            steps: vec![vec![
                step(sharpen, 1, false),
                step(background, 2, true),
                step(noise, 3, false),
            ]],
            ..Bands::default()
        };
        let draw = |reached: &[(uuid::Uuid, Option<f32>)]| {
            let (state, missing) = bands.state_after(0, reached);
            (bands.planes(0, state), state.background, missing)
        };
        assert_eq!(draw(&[]), ((0, None), 0.0, vec![]));
        assert_eq!(draw(&[(sharpen, None)]), ((1, None), 0.0, vec![]));
        // A correction blends into the state before it, by its strength.
        assert_eq!(
            draw(&[(sharpen, None), (background, Some(0.5))]),
            ((1, Some(2)), 0.5, vec![])
        );
        // A step after it took it at its strength.
        assert_eq!(
            draw(&[(sharpen, None), (background, Some(0.5)), (noise, None)]),
            ((3, None), 0.0, vec![])
        );
        // A step the store has not run is listed, and the band is drawn
        // after the last it has.
        assert_eq!(
            draw(&[(sharpen, None), (missing, None)]),
            ((1, None), 0.0, vec![missing])
        );
        // A step moved since the store was prepared: the states after it
        // hold the old order, so none stands for the new one.
        assert_eq!(
            draw(&[(background, Some(1.0)), (noise, None), (sharpen, None)]),
            ((0, None), 0.0, vec![background, noise, sharpen])
        );
        assert_eq!(
            draw(&[(sharpen, None), (noise, None), (background, Some(1.0))]),
            ((1, None), 0.0, vec![noise, background])
        );
        assert!(bands.has_step(0, noise, false) && !bands.has_step(0, missing, false));
    }

    #[test]
    fn a_store_from_before_each_step_had_a_plane_keeps_its_tools_and_background() {
        let names: Vec<String> = ["ha", "oiii", "ha@tools", "ha@background", "oiii@background"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        let tools_first = record_states(&serde_json::json!({}), &names);
        assert_eq!(
            tools_first["ha"],
            [
                (StateKey::Tools, "ha@tools".to_string(), false),
                (StateKey::Background, "ha@background".to_string(), true),
            ]
        );
        assert_eq!(tools_first["oiii"].len(), 1);
        let background_first =
            record_states(&serde_json::json!({ "background_first": true }), &names);
        assert_eq!(background_first["ha"][0].0, StateKey::Background);
        // The tools' state stands for every tool step in a row, and the
        // correction for the background step after them.
        let bands = Bands {
            tile_band: vec![0],
            steps: vec![tools_first["ha"]
                .iter()
                .enumerate()
                .map(|(at, (key, _, correction))| BandStep {
                    key: *key,
                    channel: at + 2,
                    correction: *correction,
                })
                .collect()],
            ..Bands::default()
        };
        let [one, two, background] = [(); 3].map(|_| uuid::Uuid::new_v4());
        let (state, missing) =
            bands.state_after(0, &[(one, None), (two, None), (background, Some(0.5))]);
        assert_eq!((state.state, state.background, missing), (2, 0.5, vec![]));
        // Any tool step finds the tools' state; a background step, the
        // correction.
        let any = uuid::Uuid::new_v4();
        assert!(matches(StateKey::Tools, any, false) && !matches(StateKey::Tools, any, true));
        assert!(matches(StateKey::Background, any, true));
        // A record that lists states is read as it is.
        let step = uuid::Uuid::new_v4();
        let listed = record_states(
            &serde_json::json!({ "states": { "ha": [
                { "step": step.to_string(), "plane": format!("ha@step-{step}"), "correction": false }
            ] } }),
            &names,
        );
        assert_eq!(listed["ha"][0].0, StateKey::Step(step));
        assert!(!listed.contains_key("oiii"));
    }

    #[test]
    fn core_compression_goes_before_any_stretch_but_a_layered_one() {
        // A faint sky with a bright core, at full and quarter resolution.
        let (width, height) = (64, 64);
        let value = |x: usize, y: usize| {
            let r2 = (x as f32 - 32.0).powi(2) + (y as f32 - 32.0).powi(2);
            100.0 + ((x * 7 + y * 13) % 11) as f32 + 5000.0 * (-r2 / 200.0).exp()
        };
        let full: Vec<f32> = (0..width * height)
            .map(|at| value(at % width, at / width))
            .collect();
        let quarter: Vec<f32> = (0..16 * 16)
            .map(|at| {
                let (x, y) = ((at % 16) * 4, (at / 16) * 4);
                (0..16).map(|k| value(x + k % 4, y + k / 4)).sum::<f32>() / 16.0
            })
            .collect();
        let mut band = BandStretch::analyse(&full).unwrap();
        band.set_quarter(&quarter, 16, 16);
        let core = Stretch::Core(CoreCompression {
            amount: 0.6,
            threshold: 10.0,
            scale: 8.0,
        });
        let auto = StretchModel::AutoMtf(StretchParams::default());
        let compressed = band.transfer(
            &[core.clone(), Stretch::Model(auto.clone())],
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        let at = compressed
            .stages
            .iter()
            .position(|stage| matches!(stage, TransferStage::Core(_)))
            .expect("a core stage");
        let curve = compressed
            .stages
            .iter()
            .position(|stage| {
                matches!(
                    stage,
                    TransferStage::Curve(_) | TransferStage::TailedCurve { .. }
                )
            })
            .expect("the stretch");
        assert!(at < curve, "the compression comes before the stretch");
        // At the core, the compressed picture is darker than the plain one.
        let plain = band.transfer(&[auto], 0.0, (0.0, 0.75), &|_| None, &mut Vec::new());
        let centre = |transfer: &Transfer| {
            let mut sample = [value(32, 32)];
            transfer.apply_guided(&mut sample, [32, 32], 1, &|_| None);
            sample[0]
        };
        assert!(
            centre(&compressed) < centre(&plain) - 0.01,
            "{} against {}",
            centre(&compressed),
            centre(&plain)
        );
        // A layered stretch reads maps of its own: no core stage goes first.
        let layered: StretchModel =
            serde_json::from_value(serde_json::json!({ "type": "layered" })).unwrap();
        let alone = band.transfer(
            &[core, Stretch::Model(layered)],
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        assert!(!alone
            .stages
            .iter()
            .any(|stage| matches!(stage, TransferStage::Core(_))));
    }

    /// A masked stretch that is the band's first works up to the band's
    /// brightest sample, where the other stretches work up to the range's
    /// white, which one sample in a thousand exceeds. So the sky comes up
    /// to the target, a star a fifth as bright as the brightest stays well
    /// under white, and only the brightest sample is white. It takes no
    /// core compression.
    #[test]
    fn a_masked_first_stretch_works_up_to_the_brightest_sample() {
        // A faint sky with one bright star and a fainter one.
        let (width, height) = (128, 128);
        let star = |x: usize, y: usize, at: (f32, f32), peak: f32| {
            let r2 = (x as f32 - at.0).powi(2) + (y as f32 - at.1).powi(2);
            peak * (-r2 / 8.0).exp()
        };
        let value = |x: usize, y: usize| {
            100.0
                + ((x * 7 + y * 13) % 11) as f32
                + star(x, y, (40.0, 40.0), 50_000.0)
                + star(x, y, (90.0, 80.0), 10_000.0)
        };
        let full: Vec<f32> = (0..width * height)
            .map(|at| value(at % width, at / width))
            .collect();
        let mut band = BandStretch::analyse(&full).unwrap();
        band.brightest = Some(value(40, 40));
        let masked: StretchModel =
            serde_json::from_value(serde_json::json!({ "type": "masked" })).unwrap();
        let sdr = (0.0, 0.75);
        let draw = |stages: &[Stretch], hdr: (f64, f64)| {
            band.transfer(stages, 0.0, hdr, &|_| None, &mut Vec::new())
        };
        let core = Stretch::Core(CoreCompression {
            amount: 0.6,
            threshold: 10.0,
            scale: 8.0,
        });
        let transfer = draw(&[core, Stretch::Model(masked.clone())], sdr);
        let kinds: Vec<&str> = transfer
            .stages
            .iter()
            .map(|stage| match stage {
                TransferStage::Domain(_) => "domain",
                TransferStage::Scale(_) => "scale",
                TransferStage::Curve(ResolvedCurve::Masked(_)) => "masked",
                TransferStage::Clamp { .. } => "clamp",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["domain", "scale", "masked", "clamp"]);
        let sky = transfer.map(105.0);
        let fainter = transfer.map(value(90, 80));
        let brightest = transfer.map(value(40, 40));
        assert!((sky - 0.125).abs() < 0.03, "{sky}");
        assert!(fainter > 0.5 && fainter < 0.95, "{fainter}");
        assert!((brightest - 1.0).abs() < 1e-4, "{brightest}");
        // The automatic midtones stretch draws the fainter star as white.
        let auto = draw(
            &[Stretch::Model(StretchModel::AutoMtf(
                StretchParams::default(),
            ))],
            sdr,
        );
        assert!(auto.map(value(90, 80)) > 0.99);

        // In an HDR picture the stretch continues above the knee into the
        // headroom, and the brightest sample is at the peak.
        let hdr = draw(&[Stretch::Model(masked.clone())], (2.0, 0.75));
        assert!(matches!(
            hdr.stages[..],
            [
                TransferStage::Domain(_),
                TransferStage::Scale(_),
                TransferStage::TailedCurve {
                    curve: ResolvedCurve::Masked(_),
                    ..
                },
                TransferStage::Clamp { .. }
            ]
        ));
        assert!((hdr.map(105.0) - sky).abs() < 1e-4);
        assert!(hdr.map(value(40, 40)) > 1.2);

        // After another stretch it reads what that stretch left, which is
        // within 0 to 1 already, and is not scaled.
        let later = draw(
            &[
                Stretch::Model(StretchModel::Linear {
                    black: 0.0,
                    white: 40.0,
                }),
                Stretch::Model(masked),
            ],
            sdr,
        );
        assert!(!later
            .stages
            .iter()
            .any(|stage| matches!(stage, TransferStage::Scale(_))));
        assert!(later
            .stages
            .iter()
            .any(|stage| matches!(stage, TransferStage::Curve(ResolvedCurve::Masked(_)))));
    }

    #[test]
    fn a_ghs_stretch_s_own_hdr_settings_take_the_place_of_the_picture_s_knee() {
        // A faint sky with a bright core, far above the stretch's range.
        let (width, height) = (64, 64);
        let value = |x: usize, y: usize| {
            let r2 = (x as f32 - 32.0).powi(2) + (y as f32 - 32.0).powi(2);
            100.0 + ((x * 7 + y * 13) % 11) as f32 + 5000.0 * (-r2 / 40.0).exp()
        };
        let full: Vec<f32> = (0..width * height)
            .map(|at| value(at % width, at / width))
            .collect();
        let quarter: Vec<f32> = (0..16 * 16)
            .map(|at| {
                let (x, y) = ((at % 16) * 4, (at / 16) * 4);
                (0..16).map(|k| value(x + k % 4, y + k / 4)).sum::<f32>() / 16.0
            })
            .collect();
        let mut band = BandStretch::analyse(&full).unwrap();
        band.set_quarter(&quarter, 16, 16);
        let (black, white) = band.domain.input_range();
        band.brightest = Some(black + (white - black) * 4.0);
        let ghs = |own: serde_json::Value| -> StretchModel {
            let mut model = serde_json::json!({
                "type": "ghs", "stretch_factor": 3.0, "local_intensity": 2.0,
                "symmetry_point": 0.1, "protect_shadows": 0.0, "protect_highlights": 1.0,
                "black": 0.0, "white": 1.0,
            });
            for (key, value) in own.as_object().unwrap() {
                model[key] = value.clone();
            }
            serde_json::from_value(model).unwrap()
        };
        let tail = |model: &StretchModel, hdr: (f64, f64)| {
            let transfer = band.transfer(
                std::slice::from_ref(model),
                0.0,
                hdr,
                &|_| None,
                &mut Vec::new(),
            );
            let tail = transfer.stages.iter().find_map(|stage| match stage {
                TransferStage::TailedCurve { tail, .. } => Some(*tail),
                _ => None,
            });
            (transfer, tail.expect("a tail"))
        };
        // Without settings of its own the stretch follows the picture's knee.
        let plain = ghs(serde_json::json!({}));
        let (_, high) = tail(&plain, (2.0, 0.75));
        let (_, low) = tail(&plain, (2.0, 0.5));
        assert!(low.knee_input < high.knee_input);
        // With a start of its own it leaves there, whatever the knee.
        let own = ghs(serde_json::json!({ "headroom_start": 0.6 }));
        let (transfer, at_high) = tail(&own, (2.0, 0.75));
        let (_, at_low) = tail(&own, (2.0, 0.5));
        assert_eq!(at_high, at_low);
        assert!((at_high.knee_input - 0.6).abs() < 1e-9);
        // The brightest sample reaches the picture's peak, and the samples
        // on the way to it rise.
        let sample = |unit: f32| black + (white - black) * unit;
        let mut levels = [
            sample(0.3),
            sample(0.6),
            sample(1.0),
            sample(2.0),
            sample(4.0),
        ];
        transfer.apply(&mut levels);
        assert!(
            levels.windows(2).all(|pair| pair[0] < pair[1]),
            "{levels:?}"
        );
        let peak = seiza_stretch::extended_srgb_encode(4.0);
        assert!((levels[4] - peak).abs() < 2e-3, "{levels:?}");
        // At half strength it reaches one of the two stops.
        let half = ghs(serde_json::json!({ "headroom_start": 0.6, "headroom_strength": 0.5 }));
        let (transfer, _) = tail(&half, (2.0, 0.75));
        let mut brightest = [sample(4.0)];
        transfer.apply(&mut brightest);
        let one_stop = seiza_stretch::extended_srgb_encode(2.0);
        assert!((brightest[0] - one_stop).abs() < 2e-3, "{brightest:?}");
        // At no strength nothing is brighter than white.
        let none = ghs(serde_json::json!({ "headroom_strength": 0.0 }));
        let (transfer, _) = tail(&none, (2.0, 0.75));
        let mut levels = [sample(1.0), sample(2.0), sample(4.0)];
        transfer.apply(&mut levels);
        assert!(levels.iter().all(|level| *level <= 1.0), "{levels:?}");
        assert!((levels[2] - 1.0).abs() < 2e-3, "{levels:?}");
        // In an SDR picture the settings change nothing.
        let sdr = |model: &StretchModel| {
            let transfer = band.transfer(
                std::slice::from_ref(model),
                0.0,
                (0.0, 0.75),
                &|_| None,
                &mut Vec::new(),
            );
            let mut levels = [sample(0.05), sample(0.3), sample(0.9), sample(3.0)];
            transfer.apply(&mut levels);
            levels
        };
        assert_eq!(sdr(&half), sdr(&plain));
    }

    /// A band like a comet's: a starless sky, so the range's white is
    /// barely above it, and a head that rises from just above the sky to
    /// a nucleus a hundred times that white.
    fn comet_band() -> (BandStretch, [f32; 5]) {
        let samples: Vec<f32> = (0..40_000)
            .map(|at| 700.0 + (at % 97) as f32 * 0.5)
            .collect();
        let mut band = BandStretch::analyse(&samples).unwrap();
        let (black, white) = band.domain.input_range();
        let unit = |unit: f32| black + (white - black) * unit;
        // The quarter-resolution copy holds the head too, its samples
        // means of sixteen, so its nucleus is fainter than the brightest.
        let mut quarter = samples[..256].to_vec();
        for (at, level) in [1.5, 3.0, 10.0, 40.0, 100.0].into_iter().enumerate() {
            quarter[120 + at] = unit(level);
        }
        band.set_quarter(&quarter, 16, 16);
        band.brightest = Some(unit(120.0));
        (
            band,
            [unit(1.5), unit(3.0), unit(10.0), unit(40.0), unit(100.0)],
        )
    }

    /// A calibration against a Gaia DR4 catalog names the release in its
    /// note, with the stars whose spectra predicted their colors.
    #[test]
    fn a_calibration_against_gaia_dr4_names_the_release() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("picture.pgtiles");
        std::fs::write(
            psf_studio_core::prepare::prepared_record_path(&store),
            serde_json::json!({
                "calibration": {
                    "status": "done", "gains": [1.2, 1.0, 0.9], "stars": 310,
                    "with_spectra": 290, "gaia_release": "dr4"
                }
            })
            .to_string(),
        )
        .unwrap();
        let mut bands = Bands::of_samples(vec![vec![1.0; 16]; 3]);
        bands.names = ["red", "green", "blue"].map(str::to_string).to_vec();
        bands.read_calibration(&store);
        assert_eq!(
            bands.calibration,
            "Calibrated on 310 Gaia DR4 stars, 290 with their Gaia spectra"
        );
    }

    /// A calibration that kept the camera's colors, as without LRGB
    /// filters, says so and why in its note.
    #[test]
    fn a_calibration_in_the_camera_s_colors_says_why() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("picture.pgtiles");
        std::fs::write(
            psf_studio_core::prepare::prepared_record_path(&store),
            serde_json::json!({
                "calibration": {
                    "status": "done", "gains": [1.2, 1.0, 0.9], "stars": 40,
                    "camera_channels": "no LRGB filters are chosen; choose them under LRGB filters"
                }
            })
            .to_string(),
        )
        .unwrap();
        let mut bands = Bands::of_samples(vec![vec![1.0; 16]; 3]);
        bands.names = ["red", "green", "blue"].map(str::to_string).to_vec();
        bands.read_calibration(&store);
        assert_eq!(
            bands.calibration,
            "Calibrated on 40 Gaia stars. Colors kept as the camera recorded them: \
             no LRGB filters are chosen; choose them under LRGB filters"
        );
    }

    /// Where a picture's colors and its lines are both calibrated and one
    /// of the two cannot be, the note says which and why.
    #[test]
    fn a_calibration_of_colors_and_lines_says_which_was_left_out() {
        let note = |calibration: serde_json::Value| {
            let folder = tempfile::tempdir().unwrap();
            let store = folder.path().join("picture.pgtiles");
            std::fs::write(
                psf_studio_core::prepare::prepared_record_path(&store),
                serde_json::json!({ "calibration": calibration }).to_string(),
            )
            .unwrap();
            let mut bands = Bands::of_samples(vec![vec![1.0; 16]; 3]);
            bands.names = ["red", "green", "blue"].map(str::to_string).to_vec();
            bands.read_calibration(&store);
            bands.calibration
        };
        let no_lines = note(serde_json::json!({
            "status": "done", "gains": [1.2, 1.0, 0.9], "stars": 40,
            "lines_skipped": "too few stars"
        }));
        assert_eq!(
            no_lines,
            "Calibrated on 40 Gaia stars. Narrowband not calibrated: too few stars"
        );
        let no_rgb = note(serde_json::json!({
            "status": "lines", "gains": [["ha", 1.0], ["oiii", 1.3]], "stars": 12,
            "rgb_skipped": "too few stars"
        }));
        assert!(
            no_rgb.ends_with(". RGB not calibrated: too few stars"),
            "{no_rgb}"
        );
    }

    /// Once color calibration has balanced them, every set's red, green and
    /// blue share one stretch range: a comet set's channels too, which
    /// take the first set's gains. Each channel on its own range would be
    /// pulled toward its own sky, which tints the comet and its sky.
    #[test]
    fn every_calibrated_set_s_channels_share_one_range() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("picture.pgtiles");
        std::fs::write(
            psf_studio_core::prepare::prepared_record_path(&store),
            serde_json::json!({
                "calibration": { "status": "done", "gains": [1.2, 1.0, 0.9], "stars": 40 },
                "calibrated_sets": [1, 2]
            })
            .to_string(),
        )
        .unwrap();
        let names = [
            "red",
            "green",
            "blue",
            "red.2",
            "green.2",
            "blue.2",
            "red@stars",
            "ha",
        ];
        // The comet set's red is brighter than its green and blue, as an
        // uncalibrated red sky would be.
        let level = [100.0, 100.0, 100.0, 150.0, 100.0, 90.0, 0.0, 50.0];
        let samples: Vec<Vec<f32>> = level
            .iter()
            .map(|level| (0..4_000).map(|at| level + (at % 50) as f32).collect())
            .collect();
        let mut bands = Bands::of_samples(samples);
        bands.names = names.map(str::to_string).to_vec();
        bands.read_calibration(&store);
        assert_eq!(bands.linked, [vec![0, 1, 2], vec![3, 4, 5]]);
        assert!(bands.is_calibrated());

        let stretches = bands.stretches(&[]).unwrap();
        let range = |band: usize| stretches[band].domain.input_range();
        assert_eq!(range(3), range(4));
        assert_eq!(range(4), range(5));
        assert_ne!(range(0), range(3));
        // A band in no set keeps its own range.
        assert_ne!(range(7), range(0));
        assert_eq!(bands.linked_with(7), [7]);

        // A further set whose own calibration was skipped is not balanced,
        // so its channels keep a range each.
        std::fs::write(
            psf_studio_core::prepare::prepared_record_path(&store),
            serde_json::json!({
                "calibration": { "status": "done", "gains": [1.2, 1.0, 0.9], "stars": 40 },
                "calibrated_sets": [1]
            })
            .to_string(),
        )
        .unwrap();
        bands.read_calibration(&store);
        assert_eq!(bands.linked, [vec![0, 1, 2]]);
        let stretches = bands.stretches(&[]).unwrap();
        let range = |band: usize| stretches[band].domain.input_range();
        assert_ne!(range(3), range(4));
    }

    /// A stretch's white point reaches the band's brightest sample in the
    /// range the stretch reads. After a star removal the band's range is
    /// another: its sky is all that is left, so the range is narrower and
    /// the head stands further above it. A reach measured in the stacked
    /// band's range would leave the head above the stretch's white.
    #[test]
    fn a_band_s_reach_is_measured_in_the_state_its_stretch_reads() {
        let removal = uuid::Uuid::new_v4();
        // As stacked the band has star trails, which widen its range; the
        // star removal leaves the sky alone.
        let stacked: Vec<f32> = (0..40_000)
            .map(|at| 700.0 + (at % 97) as f32 * 0.5 + if at % 50 == 0 { 400.0 } else { 0.0 })
            .collect();
        let starless: Vec<f32> = (0..40_000)
            .map(|at| 700.0 + (at % 97) as f32 * 0.5)
            .collect();
        let mut bands = Bands::of_samples(vec![stacked]);
        bands.samples[0].push(Some(starless));
        bands.steps[0].push(BandStep {
            key: StateKey::Step(removal),
            channel: 1,
            correction: false,
        });
        bands.scales = vec![6000.0];
        let (state, _) = bands.state_after(0, &[(removal, None)]);
        let as_stacked = bands.range_reach(0, &[]).unwrap();
        let read = bands.range_reach(0, &[state]).unwrap();
        assert!(
            read.brightest > 2.0 * as_stacked.brightest,
            "{read:?} {as_stacked:?}"
        );
        // It is the brightest the stretch of that state is resolved with.
        let stretches = bands.stretches(&[state]).unwrap();
        assert_eq!(stretches[0].brightest_unit(), Some(read.brightest));
    }

    /// Moving a GHS's white point down from the band's brightest brings
    /// the roll-off in evenly: a white just below the brightest draws the
    /// head nearly as a white at it does, and a white at the range's keeps
    /// the roll-off from the picture's knee.
    #[test]
    fn the_roll_off_shortens_as_a_curve_s_white_nears_the_brightest() {
        let (band, head) = comet_band();
        let drawn = |white: f64| {
            let mut ghs = crate::scene::new_stretch("ghs");
            ghs["white"] = serde_json::json!(white);
            let ghs: StretchModel = serde_json::from_value(ghs).unwrap();
            let transfer = band.transfer(
                std::slice::from_ref(&ghs),
                0.0,
                (0.0, 0.75),
                &|_| None,
                &mut Vec::new(),
            );
            let mut drawn = head;
            transfer.apply(&mut drawn);
            drawn
        };
        let (at, near, half) = (drawn(120.0), drawn(119.0), drawn(60.0));
        for (a, b) in at.iter().zip(&near) {
            assert!((a - b).abs() < 0.02, "{at:?} {near:?}");
        }
        // Half way down, the head is still drawn apart up to white.
        assert!(half.windows(2).all(|pair| pair[0] < pair[1]), "{half:?}");
        assert!(half[4] > at[4], "{half:?} {at:?}");
    }

    /// Before its white is measured from the store, and for a band with no
    /// store, an HDR picture's layered stretch ends its tail at its maps'
    /// white, after the core compression. The band's brightest sample
    /// before the compression would take the top of the headroom. A
    /// roll-off to white ends at the brightest sample, so no star's core
    /// is above it.
    #[test]
    fn an_unmeasured_layered_white_is_the_maps_in_hdr_and_the_brightest_outside() {
        let (band, _) = comet_band();
        let model: StretchModel =
            serde_json::from_value(serde_json::json!({ "type": "layered-hdr" })).unwrap();
        let white = |headroom: f64| {
            let transfer = band.transfer(
                std::slice::from_ref(&model),
                0.0,
                (headroom, 0.75),
                &|_| None,
                &mut Vec::new(),
            );
            transfer
                .stages
                .iter()
                .find_map(|stage| match stage {
                    TransferStage::Layered(stage) => Some(stage.maps.white),
                    _ => None,
                })
                .unwrap()
        };
        let brightest = band.brightest_unit().unwrap();
        assert!(white(2.0) < brightest, "{} {brightest}", white(2.0));
        assert_eq!(white(0.0), brightest);
    }

    /// In an HDR picture a steep first stretch keeps a comet's head apart
    /// all the way to the nucleus. The tail used to spend the whole
    /// headroom in the first stop above the knee and draw the head at the
    /// peak, whatever the stretch.
    #[test]
    fn in_hdr_a_comets_head_is_not_drawn_at_one_value() {
        let (band, head) = comet_band();
        for model in [
            StretchModel::AutoMtf(StretchParams::default()),
            serde_json::from_value(crate::scene::new_stretch("ghs")).unwrap(),
            serde_json::from_value(serde_json::json!({ "type": "layered-hdr" })).unwrap(),
        ] {
            let transfer = band.transfer(
                std::slice::from_ref(&model),
                0.0,
                (2.0, 0.75),
                &|_| None,
                &mut Vec::new(),
            );
            let mut drawn = head;
            transfer.apply(&mut drawn);
            assert!(
                drawn.windows(2).all(|pair| pair[0] < pair[1] - 0.02),
                "{model:?}: {drawn:?}"
            );
        }
    }

    /// A GHS whose white point is moved up to the band's brightest clips
    /// nothing, so outside an HDR picture it is drawn as it is: no
    /// roll-off reshapes the head it draws. A stretch whose white is the
    /// range's keeps the roll-off.
    #[test]
    fn a_curve_that_reaches_the_brightest_is_not_rolled_off() {
        let (band, head) = comet_band();
        let mut ghs = crate::scene::new_stretch("ghs");
        ghs["white"] = serde_json::json!(120.0);
        let ghs: StretchModel = serde_json::from_value(ghs).unwrap();
        let tailed = |model: &StretchModel| {
            band.transfer(
                std::slice::from_ref(model),
                0.0,
                (0.0, 0.75),
                &|_| None,
                &mut Vec::new(),
            )
            .stages
            .iter()
            .any(|stage| matches!(stage, TransferStage::TailedCurve { .. }))
        };
        assert!(!tailed(&ghs));
        assert!(tailed(&StretchModel::AutoMtf(StretchParams::default())));
        let transfer = band.transfer(
            std::slice::from_ref(&ghs),
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        let mut drawn = head;
        transfer.apply(&mut drawn);
        assert!(drawn.windows(2).all(|pair| pair[0] < pair[1]), "{drawn:?}");
        assert!(drawn[4] < 1.0, "{drawn:?}");
    }

    /// Outside an HDR picture the first stretch rolls off to white at the
    /// band's brightest sample: two star cores far above the range's
    /// white are drawn apart, only the brighter at white, and the sky and
    /// what is below the knee are where the curve alone puts them.
    #[test]
    fn outside_hdr_star_cores_above_white_are_not_all_drawn_white() {
        let mut samples: Vec<f32> = (0..40_000)
            .map(|at| 100.0 + (at % 211) as f32 * 0.5)
            .collect();
        samples[..5].fill(20_000.0);
        samples[5..10].fill(60_000.0);
        let mut band = BandStretch::analyse(&samples).unwrap();
        let (black, white) = band.domain.input_range();
        assert!(white < 300.0, "white is at the bright percentile: {white}");
        band.set_quarter(&samples[..256], 16, 16);
        band.brightest = Some(60_000.0);
        let auto = StretchModel::AutoMtf(StretchParams::default());
        let transfer = band.transfer(
            std::slice::from_ref(&auto),
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        let curve = transfer
            .stages
            .iter()
            .find_map(|stage| match stage {
                TransferStage::TailedCurve { curve, .. } => Some(*curve),
                _ => None,
            })
            .expect("a roll-off");
        let sky = black + (white - black) * 0.2;
        let mut drawn = [sky, white, 20_000.0, 60_000.0];
        transfer.apply(&mut drawn);
        let [sky_drawn, at_white, fainter, brightest] = drawn;
        assert!((sky_drawn - curve.map(0.2)).abs() < 1e-5, "{drawn:?}");
        assert!(at_white < fainter - 0.02, "{drawn:?}");
        assert!(fainter < brightest - 0.02, "{drawn:?}");
        assert!((brightest - 1.0).abs() < 1e-3, "{drawn:?}");
        // A later stretch has the cores apart to work with too.
        let two = band.transfer(
            &[auto.clone(), auto],
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        let mut drawn = [20_000.0, 60_000.0];
        two.apply(&mut drawn);
        assert!(drawn[0] < drawn[1], "{drawn:?}");
    }

    /// A band looked at with no stretch is drawn in proportion up to its
    /// brightest sample: a star a third as bright as the brightest is at a
    /// third, where the curve of None would draw both near white.
    #[test]
    fn a_band_viewed_with_no_stretch_is_drawn_in_proportion() {
        let mut samples: Vec<f32> = (0..40_000)
            .map(|at| 100.0 + (at % 211) as f32 * 0.5)
            .collect();
        samples[..5].fill(20_000.0);
        samples[5..10].fill(60_000.0);
        let mut band = BandStretch::analyse(&samples).unwrap();
        let (black, _) = band.domain.input_range();
        band.brightest = Some(60_000.0);
        let draw = |stage: Stretch| {
            let transfer = band.transfer(
                std::slice::from_ref(&stage),
                0.0,
                (0.0, 0.75),
                &|_| None,
                &mut Vec::new(),
            );
            let mut drawn = [20_000.0, 60_000.0];
            transfer.apply(&mut drawn);
            drawn
        };
        let [fainter, brightest] = draw(Stretch::Unstretched);
        assert!((brightest - 1.0).abs() < 1e-4, "{brightest}");
        let share = (20_000.0 - black) / (60_000.0 - black);
        assert!((fainter - share).abs() < 1e-3, "{fainter} and {share}");
        // The curve of None keeps the range's white, so both are above its
        // knee.
        let [fainter, _] = draw(Stretch::Model(StretchModel::Identity));
        assert!(fainter > 0.75, "{fainter}");
    }

    #[test]
    fn a_layered_stretch_reads_maps_of_the_whole_band_and_the_picture_s_headroom() {
        // A faint sky with a bright core, at full and quarter resolution.
        let (width, height) = (64, 64);
        let value = |x: usize, y: usize| {
            let r2 = (x as f32 - 32.0).powi(2) + (y as f32 - 32.0).powi(2);
            100.0 + ((x * 7 + y * 13) % 11) as f32 + 5000.0 * (-r2 / 40.0).exp()
        };
        let full: Vec<f32> = (0..width * height)
            .map(|at| value(at % width, at / width))
            .collect();
        let quarter: Vec<f32> = (0..16 * 16)
            .map(|at| {
                let (x, y) = ((at % 16) * 4, (at / 16) * 4);
                (0..16).map(|k| value(x + k % 4, y + k / 4)).sum::<f32>() / 16.0
            })
            .collect();
        let mut band = BandStretch::analyse(&full).unwrap();
        band.set_quarter(&quarter, 16, 16);
        let model: StretchModel =
            serde_json::from_value(serde_json::json!({ "type": "layered-hdr" })).unwrap();
        let hdr = band.transfer(
            std::slice::from_ref(&model),
            0.0,
            (2.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        let stage = hdr
            .stages
            .iter()
            .find_map(|stage| match stage {
                TransferStage::Layered(stage) => Some(stage),
                _ => None,
            })
            .expect("a layered stage");
        assert!(stage.peak() > 1.5, "{}", stage.peak());
        assert!(!stage.maps.core.is_empty());
        // An SDR picture's HDR stretch rolls off to white.
        let sdr = band.transfer(
            std::slice::from_ref(&model),
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        assert!(sdr.stages.iter().any(|stage| matches!(
            stage,
            TransferStage::Clamp { high, .. } if (*high - 1.0).abs() < 1e-4
        )));
        // Drawn over the whole band, the SDR picture stays within white.
        // The core, 50 times the sky here, rolls off toward white and
        // keeps its shape: it is not one flat value. The stretch a new
        // Stretch step starts with draws the same.
        let draw = |transfer: &Transfer| {
            let mut drawn = full.clone();
            transfer.apply_at(&mut drawn, [0, 0], width);
            drawn
        };
        let drawn = draw(&sdr);
        assert!(drawn.iter().all(|value| (0.0..=1.0).contains(value)));
        // Along a row from the core outward, each pixel is darker than
        // the one before it until the sky.
        let row = |x: usize| drawn[32 * width + x];
        for x in 35..46 {
            assert!(row(x) > row(x + 1), "{} then {}", row(x), row(x + 1));
        }
        assert!(row(35) > 0.99 && row(46) < 0.5, "{} {}", row(35), row(46));
        let near_white = drawn.iter().filter(|value| **value > 0.9999).count();
        assert!(near_white * 100 < drawn.len(), "{near_white} pixels");
        let starting: StretchModel = serde_json::from_value(
            crate::studio_model::starting_settings(crate::studio_model::flow_operations::STRETCH)
                ["model"]
                .clone(),
        )
        .unwrap();
        let started = band.transfer(
            std::slice::from_ref(&starting),
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        assert_eq!(draw(&started), drawn);
        // A second stretch after the HDR one keeps the headroom: it shapes
        // the range up to SDR white, and the transfer reaches the peak.
        let midtones: StretchModel = serde_json::from_value(serde_json::json!({
            "type": "mtf", "shadows": 0.0, "midtone": 0.4, "highlights": 1.0
        }))
        .unwrap();
        let chained = band.transfer(
            &[model.clone(), midtones.clone()],
            0.0,
            (2.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        assert!(matches!(
            chained.stages[chained.stages.len() - 2],
            TransferStage::BelowWhite(_)
        ));
        assert!(matches!(
            chained.stages.last(),
            Some(TransferStage::Clamp { high, .. }) if *high > 1.5
        ));
        // In an HDR picture any stretch reaches into the headroom: a
        // midtones stretch takes a tail up to the band's brightest, and
        // the plain layered stretch becomes the HDR one.
        let alone = band.transfer(
            std::slice::from_ref(&midtones),
            0.0,
            (2.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        assert!(alone
            .stages
            .iter()
            .any(|stage| matches!(stage, TransferStage::TailedCurve { .. })));
        let mut brightest = [*full.iter().max_by(|a, b| a.total_cmp(b)).unwrap()];
        alone.apply(&mut brightest);
        assert!(brightest[0] > 1.5, "{brightest:?}");
        // A core above the 1 of the stretch's range keeps its detail: the
        // tail reaches the peak at the band's brightest, not at that 1.
        let (_, white) = band.domain.input_range();
        band.brightest = Some(white * 8.0);
        let core = band.transfer(
            std::slice::from_ref(&midtones),
            0.0,
            (2.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        let mut levels = [white, white * 2.0, white * 4.0, white * 8.0];
        core.apply(&mut levels);
        assert!(
            levels.windows(2).all(|pair| pair[0] < pair[1]),
            "{levels:?}"
        );
        let peak = core.stages.iter().find_map(|stage| match stage {
            TransferStage::TailedCurve { tail, .. } => Some(tail.peak),
            _ => None,
        });
        assert!(
            peak.is_some_and(|peak| (levels[3] - peak).abs() < 1e-3),
            "{levels:?} {peak:?}"
        );
        band.brightest = None;
        let sdr_alone = band.transfer(
            std::slice::from_ref(&midtones),
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        // Without a brightest sample the roll-off ends at the brightest of
        // the quarter-resolution copy, and reaches white there.
        let sdr_peak = sdr_alone.stages.iter().find_map(|stage| match stage {
            TransferStage::TailedCurve { tail, .. } => Some(tail.peak),
            _ => None,
        });
        assert!(
            sdr_peak.is_some_and(|peak| (peak - 1.0).abs() < 1e-6),
            "{sdr_peak:?}"
        );
        let layered: StretchModel =
            serde_json::from_value(serde_json::json!({ "type": "layered" })).unwrap();
        let hdr_layered = band.transfer(
            std::slice::from_ref(&layered),
            0.0,
            (2.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        let reach = hdr_layered.stages.iter().find_map(|stage| match stage {
            TransferStage::Layered(stage) => Some(stage.peak()),
            _ => None,
        });
        assert!(reach.is_some_and(|peak| peak > 1.5), "{reach:?}");
        // After an SDR stretch, a second one clips at white as before.
        let plain = band.transfer(
            &[midtones.clone(), midtones],
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        assert!(matches!(
            plain.stages.last(),
            Some(TransferStage::Clamp { high, .. }) if *high == 1.0
        ));
    }

    #[test]
    fn star_cores_wait_for_their_plane_then_read_it() {
        let full: Vec<f32> = (0..64 * 64)
            .map(|at| 100.0 + (at % 13) as f32 + if at == 2080 { 3000.0 } else { 0.0 })
            .collect();
        let mut band = BandStretch::analyse(&full).unwrap();
        band.set_quarter(&full[..16 * 16], 16, 16);
        let model: StretchModel = serde_json::from_value(serde_json::json!({
            "type": "layered", "dynamic_range_compression": 0.8
        }))
        .unwrap();
        let fine = |stages: &[TransferStage]| {
            stages.iter().find_map(|stage| match stage {
                TransferStage::Layered(stage) => Some(stage.fine),
                _ => None,
            })
        };
        // Before the plane is done the stretch is drawn without star cores,
        // and asks for it.
        let mut missing = Vec::new();
        let waiting = band.transfer(
            std::slice::from_ref(&model),
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut missing,
        );
        assert_eq!(fine(&waiting.stages), Some(None));
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].kind, DerivedKind::Fine);
        // Once it is done, the stage reads it.
        let key = missing[0].clone();
        let ready = band.transfer(
            std::slice::from_ref(&model),
            0.0,
            (0.0, 0.75),
            &|wanted| (*wanted == key).then_some(7),
            &mut Vec::new(),
        );
        assert_eq!(fine(&ready.stages), Some(Some(7)));
    }

    #[test]
    fn whole_image_samples_replace_the_patches() {
        let bands = Bands::of_samples(vec![vec![0.5; 16]; 8]);
        let channels: Vec<Vec<f32>> = (0..bands.plane_scales.len())
            .map(|channel| vec![channel as f32; 10])
            .collect();
        let sampled = bands.with_whole_samples(&channels);
        for band in 0..sampled.len() {
            let stacked = sampled.samples[band][0].as_ref().unwrap();
            assert_eq!(stacked, &channels[sampled.tile_band[band]]);
        }
    }

    #[test]
    fn a_band_with_no_stretch_is_left_linear() {
        let samples: Vec<f32> = (0..4000).map(|index| 100.0 + (index % 97) as f32).collect();
        let band = BandStretch::analyse(&samples).unwrap();
        // No stretch: the band's range mapped to 0 to 1, and no curve. The
        // view stretch is given as a stretch when a view wants one.
        let linear = band.transfer::<Stretch>(&[], 0.0, (0.0, 0.75), &|_| None, &mut Vec::new());
        assert!(linear
            .stages
            .iter()
            .all(|stage| !matches!(stage, TransferStage::Curve(_))));
        let viewed = band.transfer(
            &[StretchModel::AutoMtf(StretchParams::default())],
            0.0,
            (0.0, 0.75),
            &|_| None,
            &mut Vec::new(),
        );
        assert!(viewed
            .stages
            .iter()
            .any(|stage| matches!(stage, TransferStage::Curve(_))));
    }
}

/// How the calibration note begins the reason red, green and blue were not
/// converted from the camera's colors into the picture's space.
pub const CAMERA_COLORS: &str = "Colors kept as the camera recorded them";

/// What a record's narrowband calibration says: the lines' gains, H-alpha's
/// 1, so lines of equal flux come out equal. `None` without one.
fn line_words(lines: &serde_json::Value) -> Option<String> {
    let gains = lines["gains"].as_array()?;
    let words: Vec<String> = gains
        .iter()
        .filter_map(|pair| {
            let role = pair[0].as_str()?;
            let gain = pair[1].as_f64()?;
            let name = match role {
                "ha" => "H-alpha",
                "oiii" => "OIII",
                "sii" => "SII",
                other => other,
            };
            Some(format!("{name} x{gain:.2}"))
        })
        .collect();
    Some(format!(
        "Narrowband lines calibrated on {} Gaia stars: {}",
        lines["stars"].as_u64().unwrap_or(0),
        words.join(", ")
    ))
}

#[cfg(test)]
mod line_word_tests {
    use super::line_words;

    #[test]
    fn a_narrowband_calibration_reads_as_each_lines_gain() {
        let record = serde_json::json!({
            "gains": [["sii", 1.42], ["ha", 1.0], ["oiii", 0.81]],
            "stars": 31
        });
        assert_eq!(
            line_words(&record).as_deref(),
            Some("Narrowband lines calibrated on 31 Gaia stars: SII x1.42, H-alpha x1.00, OIII x0.81")
        );
        assert_eq!(line_words(&serde_json::Value::Null), None);
    }
}
