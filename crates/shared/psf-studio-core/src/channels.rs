//! Channel stacks on one grid: registered onto the first, with the
//! document's Linear steps run on them in order, ready for a tile store.
//!
//! PSF Guard prepares a Studio picture with this, and PSF Studio does too
//! when it opens stack files itself. What runs the processing tools is a
//! [`LinearTools`]: PSF Guard's workers, or none.

use crate::color::{
    correct_channel_backgrounds_in_frames, fit_continuum_line, interleave, place_on_reference,
    protected_regions_in_frame, register_channels, role_name, BackgroundEvent, ContinuumMode,
    EmissionProcessing, StackBackgroundExtraction, StackColorRole,
};
use crate::image_steps::{Domain, ImageShape, Region};
use crate::stacked_comet::StackedComet;
use crate::star_parts::StarParts;
use crate::studio::{
    made_input, stars_channel, step_channel, InputName, RegionReader, StudioError,
};
use anyhow::{anyhow, bail, Context, Result};
use seiza_background::BackgroundFit;
use seiza_stacking::{GpuOptions, LinearImage};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// How one channel was placed on the reference channel's grid.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelPlacement {
    pub role: StackColorRole,
    /// `None` for the reference channel, which is not moved.
    pub registration: Option<ChannelRegistration>,
    /// For a stack made on a comet, where it put the comet on the grid.
    pub comet: Option<PlacedComet>,
}

/// Where a stack made on a comet ([`CometPlacement`]) put the comet on the
/// picture's grid.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedComet {
    /// The nucleus, at the moment every comet stack is moved to.
    pub nucleus: (f64, f64),
    /// The line the nucleus drew across the stack of the same frames made
    /// on the stars: where that stack's stars hold pieces of the smeared
    /// comet.
    pub path: Vec<(f64, f64)>,
    /// Whether the nucleus was measured in the stack's pixels, because the
    /// stack's headers do not record it: the path is then the nucleus
    /// alone.
    pub measured: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelRegistration {
    pub rms_error_pixels: f64,
    pub drift_pixels: f64,
    pub matched_stars: usize,
}

/// One state a store keeps of a channel: the channel after one Linear step
/// that changed it.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelState {
    /// The step, by its id in the document.
    pub step: uuid::Uuid,
    /// The plane that holds the channel after the step ([`step_channel`]).
    pub plane: String,
    /// Whether the plane is a background correction in full, which the
    /// canvas blends into the state before it by the step's strength.
    pub correction: bool,
}

/// Channel stacks on one grid: a linear image with one channel per plane.
///
/// The planes are, in order: every stack as it came; then, for each Linear
/// step that changed a channel, in the order the steps ran, the channel
/// after it ([`step_channel`]), with the stars a star removal took out
/// ([`stars_channel`]) and a line with its continuum subtracted. A
/// background extraction's plane is the channel corrected in full, and a
/// strength between is a blend with the state before it, because Seiza's
/// correction changes each sample in proportion to the strength and
/// resampling keeps proportions. So a person can move the strength and see
/// the result at once, with no refit. A step after it took the channel at
/// the step's strength.
///
/// The channels stay as separate planes, as Seiza gave them. A region is
/// interleaved when it is read, so the channels are never copied whole.
pub struct RegisteredChannels {
    shape: ImageShape,
    planes: Vec<Vec<f32>>,
    /// A name for each plane: the channel's role, and for a channel's
    /// other planes, the channel's name with what the plane holds.
    pub names: Vec<String>,
    pub placements: Vec<ChannelPlacement>,
    /// Each channel's fitted background, for each background extraction.
    pub backgrounds: Vec<(StackColorRole, BackgroundFit)>,
    /// The processing tools that ran on each channel, one per tool step,
    /// by name.
    pub tools: Vec<(StackColorRole, String)>,
    /// What continuum subtraction did for each emission line it was asked
    /// for, in words.
    pub continuum: Vec<(StackColorRole, String)>,
    /// The stars measured as saturated in each stack continuum subtraction
    /// read that has no clipping map, by the channel's name, on the
    /// reference grid ([`crate::saturated_stars`]).
    pub saturated: BTreeMap<String, Vec<crate::saturated_stars::SaturatedStar>>,
    /// Each channel's states after the Linear steps that changed it, in
    /// the order they ran, by the channel's name.
    pub states: BTreeMap<String, Vec<ChannelState>>,
    /// For each channel whose stars a tool took out, the plane of the
    /// channel just after that tool: the image the stars add back to.
    pub starless: BTreeMap<String, String>,
    /// The strength each background extraction ran at, by its step: what
    /// the steps after it took, and [`RegisteredChannels::last_state`]
    /// gives.
    strengths: BTreeMap<uuid::Uuid, f32>,
    /// The gain each Linear fit gave each channel it fitted, by the
    /// channel's name, with the fit's step: what the channel's states from
    /// that step on were multiplied by. Color calibration takes it back
    /// out of them ([`RegisteredChannels::scale_channel`]).
    fits: BTreeMap<String, Vec<(uuid::Uuid, f32)>>,
    /// What each sum of lines was made from, in words, by the sum's name:
    /// the weight each line had, and whether the weights were measured.
    pub sums: Vec<(String, String)>,
    /// How each stack's saturated parts were filled from shorter
    /// exposures, or why they were not, by the input's name.
    pub short_exposures: Vec<(String, String)>,
    /// The empty edges found in each stack that has them, by the input's
    /// name ([`crate::empty_edges`]): pixels no measurement reads and the
    /// automatic crop removes.
    pub empty_edges: Vec<(String, crate::empty_edges::EmptyEdges)>,
}

/// One sum of a set's stacks to make as an input of its own
/// ([`crate::line_sum`]), after the Linear steps have run, from each stack
/// in its last linear state: the narrowband lines, or luminance, red,
/// green and blue.
#[derive(Clone, Debug, PartialEq)]
pub struct LineSum {
    /// The input the sum is, such as `ha@sum` or `luminance@sum`.
    pub name: String,
    /// The stacks to add, by their roles.
    pub lines: Vec<StackColorRole>,
    /// The stack whose level the others are brought to, and the sum has.
    pub level: StackColorRole,
    /// A weight for each stack, as a person set them. `None` measures
    /// them, as the sum's kind does ([`crate::line_sum::Kind`]).
    pub weights: Option<Vec<f64>>,
}

/// Continuum subtraction: its settings, where each channel's stack
/// clipped, in the channel's own frame, as its stacker recorded it, and
/// what a person painted over the stars measured as saturated in a stack
/// without such a map, by the channel's name
/// ([`crate::studio::Document::saturated_star_touch_ups`]).
pub struct ChannelContinuum {
    pub config: EmissionProcessing,
    pub clipping: BTreeMap<StackColorRole, LinearImage>,
    pub touch_ups: BTreeMap<String, Vec<crate::studio::Stroke>>,
}

/// The name of the channel that holds an emission line with the continuum
/// under it subtracted, in a store that keeps both.
pub fn line_channel(channel: &str) -> String {
    crate::studio::made_input(channel, crate::studio::Made::Line)
}

/// One Linear step that changes the samples of the channels it is for, as
/// preparing a store runs them: in the document's order. `T` is one
/// processing tool with its settings, as the [`LinearTools`] that run it
/// read it.
pub enum LinearStep<T> {
    /// One processing tool: on one channel, or on a color group's channels
    /// combined into one color image.
    Tool {
        step: uuid::Uuid,
        roles: Vec<StackColorRole>,
        /// What progress calls the channels: an input's name or a group's.
        label: String,
        tool: T,
        /// Whether the tool runs a second time on the channel shifted by
        /// [`SHIFTED_PASS`] pixels, and the two results are averaged, so
        /// the seams between the tiles BlurXTerminator works in fall in
        /// different places and blur out.
        shifted: bool,
        /// Whether the tool runs on the stars a star removal took out of
        /// `roles`' channels, rather than on the channels. The stars are
        /// an input like any other; a channel with no stars taken out yet
        /// is passed over.
        stars: bool,
    },
    /// Seiza's deconvolution of one channel, or of its stars.
    Deconvolution {
        step: uuid::Uuid,
        role: StackColorRole,
        config: seiza_deconvolution::DeconvolutionConfig,
        /// Whether it deconvolves the stars taken out of the channel.
        stars: bool,
    },
    /// A linear fit of the channels given to one of them, `reference`:
    /// each other channel takes the offset and gain that bring its levels
    /// to the reference's ([`crate::linear_fit`]).
    LinearFit {
        step: uuid::Uuid,
        roles: Vec<StackColorRole>,
        reference: StackColorRole,
    },
    /// A background extraction of the channels given, fitted with one model.
    Background {
        step: uuid::Uuid,
        roles: Vec<StackColorRole>,
        extraction: StackBackgroundExtraction,
        /// The tool that extracts the background in place of Seiza's
        /// model, such as GraXpert: it runs on each channel alone, and
        /// its result is the channel corrected in full.
        tool: Option<T>,
        /// The reference image the multiscale model is fitted against.
        reference: Option<Box<BackgroundReference>>,
    },
}

/// The reference image of a background extraction.
#[derive(Debug, Clone)]
pub struct BackgroundReference {
    /// The file, as the step's settings record it. Its content is what
    /// the correction is kept by.
    pub file: crate::studio::LayerFile,
    /// The file's plate solution, as the step's settings keep it for a
    /// file whose header has none.
    pub solution: Option<serde_json::Value>,
    /// The reference on the picture's grid. Without it the step cannot
    /// run, and says so.
    pub placed: Option<std::sync::Arc<crate::background_reference::ReferenceOnGrid>>,
}

impl<T> LinearStep<T> {
    /// The document step this runs.
    fn id(&self) -> uuid::Uuid {
        match self {
            LinearStep::Tool { step, .. }
            | LinearStep::Deconvolution { step, .. }
            | LinearStep::LinearFit { step, .. }
            | LinearStep::Background { step, .. } => *step,
        }
    }

    /// Whether the step runs on the stars taken out of its channels.
    fn on_stars(&self) -> bool {
        match self {
            LinearStep::Tool { stars, .. } | LinearStep::Deconvolution { stars, .. } => *stars,
            LinearStep::LinearFit { .. } | LinearStep::Background { .. } => false,
        }
    }

    fn roles(&self) -> &[StackColorRole] {
        match self {
            LinearStep::Tool { roles, .. }
            | LinearStep::LinearFit { roles, .. }
            | LinearStep::Background { roles, .. } => roles,
            LinearStep::Deconvolution { role, .. } => std::slice::from_ref(role),
        }
    }
}

/// Runs a document's processing tools and deconvolutions for
/// [`RegisteredChannels::prepare`], and keeps their results so a repeat run
/// is fast. PSF Guard runs them on its workers.
pub trait LinearTools {
    /// One processing tool with its settings.
    type Tool: Clone;

    /// Whether these run tools at all. When they do not, preparing a store
    /// leaves the tool and deconvolution steps to run later, as it does
    /// with no tools given.
    fn runs_tools(&self) -> bool {
        true
    }

    /// `chain` with `tool` after it, when one chain can run them all: each
    /// tool does something later in a chain's order than the one before
    /// it, as a chain runs its tools in that order.
    fn extend_chain(&self, chain: &[Self::Tool], tool: &Self::Tool) -> Option<Vec<Self::Tool>>;

    /// The tool's name, as [`RegisteredChannels::tools`] records it.
    fn name(&self, tool: &Self::Tool) -> String;

    /// Runs `run`'s chain of tools on its image. `progress` hears the tool
    /// running and how far the chain has got, from 0 to 1.
    fn run_chain(
        &self,
        run: &ChainRun<'_, Self::Tool>,
        progress: &dyn Fn(&str, f32),
    ) -> Result<ChainResult>;

    /// Deconvolves one channel's frame with Seiza. Returns the image and
    /// the identity its result is kept under.
    fn deconvolve(
        &self,
        config: seiza_deconvolution::DeconvolutionConfig,
        source: &str,
        revision: &str,
        frame: &seiza_stacking::FitsFrame,
    ) -> Result<(LinearImage, String)>;
}

/// One chain of tools to run on one image.
pub struct ChainRun<'a, T> {
    /// The tools, in the order they run.
    pub chain: &'a [T],
    /// The stack the image comes from, and its revision: what the result
    /// is kept by.
    pub source: &'a str,
    pub revision: &'a str,
    /// The deconvolution that made the image, when one did.
    pub deconvolution: Option<&'a str>,
    pub image: &'a LinearImage,
    /// The stack's FITS headers.
    pub headers: &'a [(String, seiza_fits::HeaderValue)],
}

/// What a chain of tools made.
pub struct ChainResult {
    pub image: LinearImage,
    /// The stars a star removal took out.
    pub stars: Option<LinearImage>,
    /// The parts a star removal kept apart from the stars.
    pub parts: StarParts,
    /// The identity each tool's result is kept under, in the chain's order.
    pub ids: Vec<String>,
}

/// The stars of one channel's stack in a file of their own, made outside
/// PSF Studio: the stars StarXTerminator or StarNet saves beside the
/// starless stack, which is then the channel's stack. They are an input of
/// the picture from the start, as the stars a star removal takes out are
/// from its step on, and the steps that run on that channel's stars run on
/// them.
///
/// The file must be the size of the stack it was taken from: it is placed
/// on the picture's grid with that stack's registration, which is measured
/// on the stack with these stars added back.
pub struct StarsFile<'a> {
    pub role: StackColorRole,
    pub path: &'a Path,
    /// What the results of tools run on the stars are kept by: the file's
    /// source and revision.
    pub revision: String,
}

/// The Linear steps to run on the channels, and what runs their tools.
pub struct LinearProgram<'a, R: LinearTools> {
    /// What runs the tools and deconvolutions. With none, or with tools
    /// that run none ([`LinearTools::runs_tools`]), tool steps and
    /// deconvolutions are passed over, and the other steps run.
    pub tools: Option<&'a R>,
    /// Each stack's source and revision, which the results are kept by.
    pub sources: BTreeMap<StackColorRole, (String, String)>,
    /// The steps, in order.
    pub steps: Vec<LinearStep<R::Tool>>,
    /// The sums of lines to make once the steps have run.
    pub sums: Vec<LineSum>,
    /// The stacks to read as they are, with the zeros at their edges kept
    /// as pixels of the picture. Every other stack has its empty edges
    /// left out ([`crate::empty_edges`]).
    pub keep_empty_edges: BTreeSet<StackColorRole>,
    /// The stack of shorter exposures that fills a stack's saturated parts,
    /// by the channel ([`crate::short_exposures`]), with the name its
    /// input has.
    pub short_exposures: BTreeMap<StackColorRole, (String, std::path::PathBuf)>,
    /// Hears the channel, the tool running on it, and how far the tool's
    /// chain has got, from 0 to 1.
    pub progress: &'a dyn Fn(&str, &str, f32),
    /// Whether a person stopped the run: checked before each step, which
    /// then ends the run with an error.
    pub stopped: &'a dyn Fn() -> bool,
    /// The masks of the steps that have one, by step: where a mask covers,
    /// the channel keeps its samples from before the step
    /// ([`StepMask`]).
    pub masks: BTreeMap<uuid::Uuid, StepMask>,
    /// The plate solution of the reference grid, the first stack's pixels,
    /// when the picture has one. A tool reads it in the headers given with
    /// each image, for the image's own pixels ([`tool_headers`]): Seiza's
    /// star removal model lists the image's stars from the star catalog
    /// with it.
    pub sky: Option<seiza::Wcs>,
}

/// Whether a FITS card is part of a plate solution: its projection,
/// reference point, matrix, SIP distortion or coordinate frame.
fn is_plate_solution_card(key: &str) -> bool {
    let key = key.to_ascii_uppercase();
    let ends = |prefixes: &[&str], endings: &[&str]| {
        prefixes.iter().any(|prefix| {
            key.strip_prefix(prefix)
                .is_some_and(|rest| endings.contains(&rest))
        })
    };
    let sip = ["A_", "B_", "AP_", "BP_"].iter().any(|prefix| {
        key.strip_prefix(prefix).is_some_and(|rest| {
            matches!(rest, "ORDER" | "DMAX")
                || matches!(rest.as_bytes(), [p, b'_', q] if p.is_ascii_digit() && q.is_ascii_digit())
        })
    });
    ends(
        &["CTYPE", "CRPIX", "CRVAL", "CDELT", "CROTA", "CUNIT"],
        &["1", "2"],
    ) || ends(&["CD", "PC"], &["1_1", "1_2", "2_1", "2_2"])
        || sip
        || matches!(
            key.as_str(),
            "LONPOLE" | "LATPOLE" | "EQUINOX" | "RADESYS" | "RADECSYS"
        )
}

/// The headers a tool reads with an image of one channel: the stack's own
/// `headers`, with the plate solution of the image's pixels in place of
/// any the stack's file records.
///
/// `sky` is the solution of the reference grid. An image on the grid, or
/// one of the channel that is the grid (`moved` is `None`), has that
/// solution. An image in the frame of a channel that is moved onto the
/// grid has it carried back through `moved`, the channel's mapping onto
/// the grid.
///
/// Without a solution for the image, the stack's own cards stay when the
/// image is in the stack's frame. They are left out when the image is on
/// another stack's grid, where they would place the sky wrongly.
fn tool_headers(
    headers: &[(String, seiza_fits::HeaderValue)],
    sky: Option<&seiza::Wcs>,
    moved: Option<seiza_stacking::SimilarityTransform>,
    on_grid: bool,
) -> Vec<(String, seiza_fits::HeaderValue)> {
    let solution = match (sky, moved) {
        (Some(sky), Some(moved)) if !on_grid => {
            // From the grid's pixels back to the channel's own.
            let (translation_x, translation_y) = moved.inverse_apply(0.0, 0.0);
            let back = seiza_stacking::SimilarityTransform {
                scale: 1.0 / moved.scale,
                rotation_radians: -moved.rotation_radians,
                translation_x,
                translation_y,
            };
            seiza_compose::transform_wcs(sky, back.as_affine()).ok()
        }
        (Some(sky), _) => Some(sky.clone()),
        (None, _) => None,
    };
    let in_own_frame = moved.is_none() || !on_grid;
    if solution.is_none() && in_own_frame {
        return headers.to_vec();
    }
    let mut cards: Vec<_> = headers
        .iter()
        .filter(|(key, _)| !is_plate_solution_card(key))
        .cloned()
        .collect();
    if let Some(solution) = solution {
        cards.extend(
            solution
                .fits_header_cards()
                .into_iter()
                .map(|(key, value)| {
                    let value = match value {
                        seiza::wcs::FitsCardValue::Text(text) => {
                            seiza_fits::HeaderValue::String(text.into())
                        }
                        seiza::wcs::FitsCardValue::Integer(number) => {
                            seiza_fits::HeaderValue::Integer(number.into())
                        }
                        seiza::wcs::FitsCardValue::Number(number) => {
                            seiza_fits::HeaderValue::Float(number)
                        }
                    };
                    (key, value)
                }),
        );
    }
    cards
}

/// A Linear step's mask: the painted mask's parts, in reference-grid
/// pixels, and what the mask is, for the identity of what follows the
/// step. After the step runs, each of its channels is
/// `mix(after, before, mask)`: where the mask covers, the channel keeps its
/// samples from before the step, and stars a star removal took out there
/// are put back. The step's own result is kept as it was, so a change to
/// the mask does not run a tool again.
#[derive(Clone, Debug)]
pub struct StepMask {
    pub parts: Vec<seiza_compose::picture::MaskPart>,
    /// A digest of the mask, which names the samples after the step.
    pub key: String,
}

/// How far one channel has got through a [`LinearProgram`], and what its
/// samples are, for the cache.
///
/// Tool steps that follow one another in a chain's order on one channel
/// are run as one chain, as PSF Guard runs a channel's chain: each tool's
/// result is kept by the chain so far, so the results of a document saved
/// before each tool was a step are found again.
struct Track<T> {
    /// The channel's samples now, in its own frame or on the reference
    /// grid.
    image: LinearImage,
    on_grid: bool,
    /// What `start` is, for the cache: the stack's revision, or the id of
    /// the step that made it.
    revision: String,
    /// A deconvolution that ran on the image `revision` names and gave
    /// `start`.
    deconvolution: Option<String>,
    /// The samples the chain in hand starts from.
    start: LinearImage,
    /// The chain in hand: the tools run on `start` so far.
    chain: Vec<T>,
    /// The id of the last step that ran since `revision`.
    last: Option<String>,
}

impl<T> Track<T> {
    fn new(image: LinearImage, revision: &str) -> Self {
        Self {
            start: image.clone(),
            image,
            on_grid: false,
            revision: revision.to_string(),
            deconvolution: None,
            chain: Vec::new(),
            last: None,
        }
    }

    /// Starts again from the samples as they are now: what ran since
    /// `revision` becomes the new revision.
    fn settle(&mut self) {
        if let Some(last) = self.last.take() {
            self.revision = last;
        }
        self.deconvolution = None;
        self.chain.clear();
        self.start = self.image.clone();
    }

    /// The samples are now `image`, made by the step `id` from the samples
    /// as they were.
    fn replace(&mut self, image: LinearImage, id: String) {
        self.image = image;
        self.settle();
        self.revision = id;
    }

    /// How a color group's revision names this channel: its revision and
    /// the last step since, as PSF Guard's group tools named it.
    fn group_part(&self) -> String {
        format!("{}:{}", self.revision, self.last.as_deref().unwrap_or(""))
    }
}

/// How far a tool's shifted second pass first moves the channel, down and
/// right, in pixels: about half the spacing of the seams BlurXTerminator
/// leaves between its tiles. [`shifted_passes`] measures the spacing from
/// the two passes and moves by half of it when this is far from that.
pub const SHIFTED_PASS: usize = 192;

/// `image` moved `by` pixels right and down on a canvas that much larger,
/// with the edges it uncovers filled by mirroring the image.
pub fn shift_mirrored(image: &LinearImage, by: [usize; 2]) -> Result<LinearImage> {
    let (width, height, channels) = (image.width, image.height, image.channels);
    let mirror = |at: isize, size: usize| -> usize {
        let size = size as isize;
        let mut at = at;
        if at < 0 {
            at = -at - 1;
        }
        if at >= size {
            at = 2 * size - at - 1;
        }
        at.clamp(0, size - 1) as usize
    };
    let [across, down] = by;
    let (out_width, out_height) = (width + across, height + down);
    let mut data = Vec::with_capacity(out_width * out_height * channels);
    for y in 0..out_height {
        let row = mirror(y as isize - down as isize, height);
        for x in 0..out_width {
            let at = (row * width + mirror(x as isize - across as isize, width)) * channels;
            data.extend_from_slice(&image.data[at..at + channels]);
        }
    }
    Ok(LinearImage::new(out_width, out_height, channels, data)?)
}

/// The part of `image` that [`shift_mirrored`] moved: `width` by `height`
/// from `by` pixels in, right and down, in each channel.
pub fn unshift(
    image: &LinearImage,
    by: [usize; 2],
    width: usize,
    height: usize,
) -> Result<LinearImage> {
    let channels = image.channels;
    let [across, down] = by;
    if image.width < width + across || image.height < height + down {
        bail!("a shifted pass came back smaller than it went");
    }
    let mut data = Vec::with_capacity(width * height * channels);
    for y in 0..height {
        let start = ((y + down) * image.width + across) * channels;
        data.extend_from_slice(&image.data[start..start + width * channels]);
    }
    Ok(LinearImage::new(width, height, channels, data)?)
}

/// What one pass of a tool made: its image, the stars a star removal took
/// out, and the parts it kept apart from the stars.
pub struct Pass {
    pub image: LinearImage,
    pub stars: Option<LinearImage>,
    pub parts: StarParts,
}

/// The seams' spacing BlurXTerminator leaves between its tiles, across and
/// down, measured from two passes of it on one image shifted apart: the
/// difference holds the seams of both, and the seams of one pass repeat at
/// the tiles' spacing. `None` along an axis where no spacing stands out.
pub fn seam_spacing(a: &LinearImage, b: &LinearImage) -> [Option<usize>; 2] {
    if a.data.len() != b.data.len() || a.width < 64 || a.height < 64 {
        return [None, None];
    }
    let (width, height, channels) = (a.width, a.height, a.channels);
    // The difference's size at each column, and at each row.
    let mut across = vec![0.0_f64; width];
    let mut down = vec![0.0_f64; height];
    for (y, row) in down.iter_mut().enumerate() {
        for (x, column) in across.iter_mut().enumerate() {
            let at = (y * width + x) * channels;
            let difference = (f64::from(a.data[at]) - f64::from(b.data[at])).abs();
            if difference.is_finite() {
                *column += difference;
                *row += difference;
            }
        }
    }
    let spacing = |profile: &[f64]| -> Option<usize> {
        // Each value less the mean around it, so the seams stand out of the
        // picture's slow changes.
        let reach = 24;
        let length = profile.len();
        let detail: Vec<f64> = (0..length)
            .map(|at| {
                let low = at.saturating_sub(reach);
                let high = (at + reach + 1).min(length);
                let mean = profile[low..high].iter().sum::<f64>() / (high - low) as f64;
                profile[at] - mean
            })
            .collect();
        // Tiles are a few hundred pixels apart.
        let (shortest, longest) = (128, 1024.min(length / 2));
        if longest <= shortest {
            return None;
        }
        let correlation = |lag: usize| -> f64 {
            detail[..length - lag]
                .iter()
                .zip(&detail[lag..])
                .map(|(a, b)| a * b)
                .sum::<f64>()
                / (length - lag) as f64
        };
        let scores: Vec<(usize, f64)> = (shortest..=longest)
            .map(|lag| (lag, correlation(lag)))
            .collect();
        let (_, best) = scores.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))?;
        // A multiple of the spacing correlates as well as the spacing: the
        // shortest lag that scores nearly as high is the spacing, at the
        // top of its own peak.
        let first = scores.iter().position(|(_, score)| *score >= 0.8 * best)?;
        let (lag, _) = scores[first..]
            .iter()
            .copied()
            .take_while(|(_, score)| *score >= 0.5 * best)
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        // It must stand well above the lags around it.
        let mut others: Vec<f64> = scores.iter().map(|(_, score)| score.abs()).collect();
        others.sort_unstable_by(f64::total_cmp);
        let typical = others[others.len() / 2];
        (best > 4.0 * typical && best > 0.0).then_some(lag)
    };
    [spacing(&across), spacing(&down)]
}

/// A tool's result averaged with a second pass on the image shifted, so the
/// seams between BlurXTerminator's tiles fall in different places and
/// average out. `run` runs the tool on an image, named with a suffix for
/// its cache. The second pass is shifted by [`SHIFTED_PASS`]; the seams are
/// measured from the two, and when half their spacing is more than 24
/// pixels from that shift, a third pass shifted by half their spacing on
/// each axis is averaged with the first in its place.
pub fn shifted_passes(
    start: &LinearImage,
    first: Pass,
    run: &mut dyn FnMut(&LinearImage, &str) -> Result<Pass>,
) -> Result<Pass> {
    let (width, height) = (start.width, start.height);
    let pass =
        |run: &mut dyn FnMut(&LinearImage, &str) -> Result<Pass>, by: [usize; 2]| -> Result<Pass> {
            let suffix = if by[0] == by[1] {
                format!("shifted:{}", by[0])
            } else {
                format!("shifted:{}x{}", by[0], by[1])
            };
            let moved = run(&shift_mirrored(start, by)?, &suffix)?;
            Ok(Pass {
                image: unshift(&moved.image, by, width, height)?,
                stars: moved
                    .stars
                    .map(|stars| unshift(&stars, by, width, height))
                    .transpose()?,
                parts: moved
                    .parts
                    .try_map(|_, part| unshift(&part, by, width, height))?,
            })
        };
    let second = pass(run, [SHIFTED_PASS; 2])?;
    let spacing = seam_spacing(&first.image, &second.image);
    let matched = spacing.map(|spacing| spacing.map(|spacing| spacing / 2).unwrap_or(SHIFTED_PASS));
    let off = matched.iter().any(|half| half.abs_diff(SHIFTED_PASS) > 24);
    let second = if off { pass(run, matched)? } else { second };
    Ok(Pass {
        image: average(&first.image, &second.image)?,
        stars: match (first.stars, second.stars) {
            (Some(first), Some(second)) => Some(average(&first, &second)?),
            (first, _) => first,
        },
        parts: first.parts.try_zip(&second.parts, average)?,
    })
}

/// Runs `run`'s chain of tools on its image, for the input or group named
/// `label`, and with `shifted` the passes on the image shifted that are
/// averaged with it ([`shifted_passes`]). Each shifted pass is kept under
/// the run's revision with the pass's suffix. Every place a Linear tool
/// runs goes through here: one input, a group's inputs combined, or stars.
fn run_passes<R: LinearTools>(
    tools: &R,
    run: &ChainRun<'_, R::Tool>,
    shifted: bool,
    label: &str,
    progress: &dyn Fn(&str, &str, f32),
) -> Result<ChainResult> {
    let once = |image: &LinearImage, revision: &str, how: &str| {
        tools
            .run_chain(
                &ChainRun {
                    chain: run.chain,
                    source: run.source,
                    revision,
                    deconvolution: run.deconvolution,
                    image,
                    headers: run.headers,
                },
                &|running, fraction| progress(label, &format!("{running}{how}"), fraction),
            )
            .map_err(|error| anyhow!("the tools of {label}: {error}"))
    };
    let mut ids = Vec::new();
    let made = tool_passes(run.image, shifted, &mut |image, suffix| {
        let outcome = match suffix {
            None => once(image, run.revision, "")?,
            Some(suffix) => once(image, &format!("{}:{suffix}", run.revision), ", shifted")?,
        };
        if suffix.is_none() {
            ids = outcome.ids;
        }
        Ok(Pass {
            image: outcome.image,
            stars: outcome.stars,
            parts: outcome.parts,
        })
    })?;
    Ok(ChainResult {
        image: made.image,
        stars: made.stars,
        parts: made.parts,
        ids,
    })
}

/// A tool's result on `start`: what `run` makes of it, and with `shifted`
/// that averaged with the passes on the image shifted ([`shifted_passes`]).
/// `run` is given the image and, for a shifted pass, the suffix that names
/// the pass for its cache. A tool on an input and a tool on a layer both
/// run their passes through here.
pub fn tool_passes(
    start: &LinearImage,
    shifted: bool,
    run: &mut dyn FnMut(&LinearImage, Option<&str>) -> Result<Pass>,
) -> Result<Pass> {
    let first = run(start, None)?;
    if !shifted {
        return Ok(first);
    }
    shifted_passes(start, first, &mut |image, suffix| run(image, Some(suffix)))
}

/// The inputs of a group as the one color image a tool runs on. A color
/// image has three channels: a group of two repeats its last.
fn color_image(mut images: Vec<LinearImage>) -> Result<LinearImage> {
    while images.len() < 3 {
        let last = images.last().context("a group has an input")?.clone();
        images.push(last);
    }
    interleave(&images[0], &images[1], &images[2]).map_err(anyhow::Error::msg)
}

/// The channel `at` of a color image [`color_image`] made.
fn color_channel(image: &LinearImage, at: usize) -> Vec<f32> {
    image.data.iter().skip(at).step_by(3).copied().collect()
}

/// Where a Linear step's mask covers, from 0 to 1 for each pixel of the
/// reference grid.
fn covered_by(mask: &StepMask, width: usize, height: usize) -> Vec<f32> {
    seiza_compose::render::paint_mask(
        &mask.parts,
        seiza_compose::ReferenceRegion {
            x: 0,
            y: 0,
            width,
            height,
        },
    )
}

/// A step's result mixed with the samples from before it through the
/// step's mask: where the mask covers, the samples from before.
fn keep_covered(after: &[f32], before: &[f32], covered: &[f32]) -> Vec<f32> {
    after
        .iter()
        .zip(before)
        .zip(covered)
        .map(|((after, before), cover)| after + (before - after) * cover)
        .collect()
}

/// The mean of two images of one size.
pub fn average(a: &LinearImage, b: &LinearImage) -> Result<LinearImage> {
    if a.data.len() != b.data.len() {
        bail!("the two passes are of different sizes");
    }
    let data = a
        .data
        .iter()
        .zip(&b.data)
        .map(|(a, b)| (a + b) * 0.5)
        .collect();
    Ok(LinearImage::new(a.width, a.height, a.channels, data)?)
}

/// The chain of tools a color group runs together, while no other step
/// changes the group's channels.
struct GroupTrack<T> {
    roles: Vec<StackColorRole>,
    source: String,
    revision: String,
    start: LinearImage,
    chain: Vec<T>,
}

fn short_digest(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(text.as_bytes());
    digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What preparing a store has in hand while it runs the Linear steps: the
/// stacks and how they are placed, each channel's samples as the steps have
/// left them, and the planes and records the store will hold.
/// [`Run::run_step`] runs one step; each kind of step has a function of its
/// own.
struct Run<'a, 'b, R: LinearTools> {
    program: &'b LinearProgram<'b, R>,
    frames: &'a [seiza_stacking::FitsFrame],
    roles: &'a [StackColorRole],
    channel_names: &'a [String],
    width: usize,
    height: usize,
    /// Places one channel's image, in the channel's own frame, on the
    /// reference grid.
    place: &'a dyn Fn(usize, LinearImage) -> Result<Vec<f32>>,
    /// How each channel is moved onto the reference grid, in the channels'
    /// order: `None` for a channel that is not moved, the reference.
    transforms: &'a [Option<seiza_stacking::SimilarityTransform>],
    names: Vec<String>,
    planes: Vec<Vec<f32>>,
    tracks: Vec<Track<R::Tool>>,
    /// The stars a star removal took out of each channel, as an input a
    /// later step runs on, from when they are taken out. On the reference
    /// grid.
    star_tracks: Vec<Option<Track<R::Tool>>>,
    states: BTreeMap<String, Vec<ChannelState>>,
    starless: BTreeMap<String, String>,
    backgrounds: Vec<(StackColorRole, BackgroundFit)>,
    strengths: BTreeMap<uuid::Uuid, f32>,
    fits: BTreeMap<String, Vec<(uuid::Uuid, f32)>>,
    tool_runs: Vec<(StackColorRole, String)>,
    group: Option<GroupTrack<R::Tool>>,
}

/// Adds a plane, or replaces one of the same name. A plane has one sample
/// for each pixel of the reference grid, `size`.
fn set_plane(
    names: &mut Vec<String>,
    planes: &mut Vec<Vec<f32>>,
    (width, height): (usize, usize),
    name: String,
    samples: Vec<f32>,
) -> Result<()> {
    if samples.len() != width * height {
        bail!(
            "{name} has {} samples, and the picture is {width} x {height} pixels",
            samples.len()
        );
    }
    match names.iter().position(|other| *other == name) {
        Some(at) => planes[at] = samples,
        None => {
            names.push(name);
            planes.push(samples);
        }
    }
    Ok(())
}

impl<'a, 'b, R: LinearTools> Run<'a, 'b, R> {
    /// Runs one Linear step on the channels it is for.
    fn run_step(&mut self, step: &LinearStep<R::Tool>) -> Result<()> {
        if (self.program.stopped)() {
            bail!("stopped");
        }
        let members: Vec<usize> = step
            .roles()
            .iter()
            .filter_map(|role| self.roles.iter().position(|other| other == role))
            .collect();
        if members.is_empty() {
            return Ok(());
        }
        if step.on_stars() {
            return self.stars_step(step, &members);
        }
        let (mask, before) = self.before_step(step, &members)?;
        let ran = match step {
            LinearStep::Tool { roles: wanted, .. } if wanted.len() == 1 => {
                self.tool_on_input(step, &members)?
            }
            LinearStep::Tool { .. } => self.tool_on_group(step, &members)?,
            LinearStep::Deconvolution { .. } => self.deconvolution(step, &members)?,
            LinearStep::LinearFit { .. } => self.linear_fit(step, &members)?,
            LinearStep::Background { .. } => self.background(step, &members)?,
        };
        if !ran {
            return Ok(());
        }
        if let Some(mask) = mask {
            self.keep_under_mask(step, &members, mask, &before)?;
        }
        self.stars_become_inputs(step, &members)
    }

    /// What a step needs before it runs: the channels' samples from
    /// before it, when it has a mask to mix them back through, and the
    /// group's chain in hand ended unless the step is its next tool.
    fn before_step(
        &mut self,
        step: &LinearStep<R::Tool>,
        members: &[usize],
    ) -> Result<(Option<&'b StepMask>, Vec<Vec<f32>>)> {
        #[allow(unused_variables)]
        let Run {
            program,
            frames,
            roles,
            channel_names,
            width,
            height,
            place,
            transforms,
            names,
            planes,
            tracks,
            star_tracks,
            states,
            starless,
            backgrounds,
            strengths,
            fits,
            tool_runs,
            group,
        } = self;
        #[allow(unused_variables)]
        let (program, frames, roles, channel_names, width, height, place) = (
            *program,
            *frames,
            *roles,
            *channel_names,
            *width,
            *height,
            *place,
        );
        #[allow(unused_variables)]
        let set = |names: &mut Vec<String>,
                   planes: &mut Vec<Vec<f32>>,
                   name: String,
                   samples: Vec<f32>| {
            set_plane(names, planes, (width, height), name, samples)
        };
        #[allow(unused_variables)]
        let position = |role: &StackColorRole| roles.iter().position(|other| other == role);
        #[allow(unused_variables)]
        let members = members.to_vec();
        // A masked step keeps its channels' samples from before it,
        // on the reference grid, to mix back where its mask covers.
        // It runs alone: no tool joins a masked tool's chain.
        // Background extraction keeps a correction the canvas blends by
        // its strength, which a mask does not follow yet.
        let mask = program.masks.get(&step.id()).filter(|_| {
            !matches!(
                step,
                LinearStep::Background { .. } | LinearStep::LinearFit { .. }
            )
        });
        let before: Vec<Vec<f32>> = match mask {
            Some(_) => {
                let mut kept = Vec::new();
                for channel in &members {
                    let track = &mut tracks[*channel];
                    track.settle();
                    kept.push(if track.on_grid {
                        track.image.data.clone()
                    } else {
                        place(*channel, track.image.clone())?
                    });
                }
                kept
            }
            None => Vec::new(),
        };
        if mask.is_some() {
            *group = None;
        }
        // A step on a group's channels ends the group's chain, unless
        // it is that group's next tool.
        let continues_group = matches!(
            (step, &group),
            (LinearStep::Tool { roles: wanted, .. }, Some(track))
                if wanted.len() > 1 && *wanted == track.roles
        );
        if !continues_group
            && group
                .as_ref()
                .is_some_and(|track| track.roles.iter().any(|role| step.roles().contains(role)))
        {
            *group = None;
        }
        Ok((mask, before))
    }

    /// Runs a step on the stars a star removal took out of its channels:
    /// a tool or a deconvolution, on one channel's stars or a group's
    /// combined.
    fn stars_step(&mut self, step: &LinearStep<R::Tool>, members: &[usize]) -> Result<()> {
        #[allow(unused_variables)]
        let Run {
            program,
            frames,
            roles,
            channel_names,
            width,
            height,
            place,
            transforms,
            names,
            planes,
            tracks,
            star_tracks,
            states,
            starless,
            backgrounds,
            strengths,
            fits,
            tool_runs,
            group,
        } = self;
        #[allow(unused_variables)]
        let (program, frames, roles, channel_names, width, height, place) = (
            *program,
            *frames,
            *roles,
            *channel_names,
            *width,
            *height,
            *place,
        );
        #[allow(unused_variables)]
        let set = |names: &mut Vec<String>,
                   planes: &mut Vec<Vec<f32>>,
                   name: String,
                   samples: Vec<f32>| {
            set_plane(names, planes, (width, height), name, samples)
        };
        #[allow(unused_variables)]
        let position = |role: &StackColorRole| roles.iter().position(|other| other == role);
        #[allow(unused_variables)]
        let members = members.to_vec();
        // The channels whose stars have been taken out by now.
        let members: Vec<usize> = members
            .into_iter()
            .filter(|channel| star_tracks[*channel].is_some())
            .collect();
        let Some(tools) = program.tools.filter(|tools| tools.runs_tools()) else {
            return Ok(());
        };
        if members.is_empty() {
            return Ok(());
        }
        let id = step.id();
        let stars_names: Vec<String> = members
            .iter()
            .map(|channel| stars_channel(&channel_names[*channel]))
            .collect();
        let before: Vec<LinearImage> = members
            .iter()
            .map(|channel| {
                star_tracks[*channel]
                    .as_ref()
                    .expect("filtered")
                    .image
                    .clone()
            })
            .collect();
        let source_of = |channel: usize| {
            format!(
                "stars:{}",
                program.sources[&roles[channel]]
                    .0
                    .trim_start_matches("mono:")
            )
        };
        let revision_of = |channel: usize| {
            star_tracks[channel]
                .as_ref()
                .map_or(String::new(), |track| track.revision.clone())
        };
        // Each result, in the order of `members`, with the id that
        // names it for what follows.
        let results: Vec<(LinearImage, String)> = match step {
            LinearStep::Tool {
                label,
                tool,
                shifted,
                ..
            } => {
                let (start, source, revision) = if members.len() == 1 {
                    (
                        before[0].clone(),
                        source_of(members[0]),
                        revision_of(members[0]),
                    )
                } else {
                    let join = |part: &dyn Fn(usize) -> String| {
                        members
                            .iter()
                            .map(|channel| part(*channel))
                            .collect::<Vec<_>>()
                            .join("+")
                    };
                    (
                        color_image(before.clone())?,
                        join(&source_of),
                        join(&revision_of),
                    )
                };
                // The stars are on the reference grid.
                let headers = tool_headers(
                    &frames[members[0]].headers,
                    program.sky.as_ref(),
                    transforms[members[0]],
                    true,
                );
                let outcome = run_passes(
                    tools,
                    &ChainRun {
                        chain: std::slice::from_ref(tool),
                        source: &source,
                        revision: &revision,
                        deconvolution: None,
                        image: &start,
                        headers: &headers,
                    },
                    *shifted,
                    label,
                    program.progress,
                )?;
                let image = outcome.image;
                let made = outcome.ids.last().cloned().unwrap_or_default();
                let made = if *shifted {
                    format!("{made}:shifted")
                } else {
                    made
                };
                let wanted = if members.len() == 1 { 1 } else { 3 };
                if (image.width, image.height, image.channels) != (width, height, wanted) {
                    bail!(
                        "the tools of {label} gave an image of {} x {} pixels with {} \
                         channel(s), and the picture is {width} x {height} pixels",
                        image.width,
                        image.height,
                        image.channels
                    );
                }
                let mut results = Vec::new();
                for at in 0..members.len() {
                    let samples: Vec<f32> = if wanted == 1 {
                        image.data.clone()
                    } else {
                        color_channel(&image, at)
                    };
                    results.push((LinearImage::new(width, height, 1, samples)?, made.clone()));
                    tool_runs.push((roles[members[at]], tools.name(tool)));
                }
                results
            }
            LinearStep::Deconvolution { config, .. } => {
                let channel = members[0];
                let label = &stars_names[0];
                (program.progress)(label, "Seiza deconvolution", 0.0);
                let frame = seiza_stacking::FitsFrame {
                    image: before[0].clone(),
                    ..frames[channel].clone()
                };
                let (restored, kept) = tools
                    .deconvolve(*config, &source_of(channel), &revision_of(channel), &frame)
                    .map_err(|error| anyhow!("the deconvolution of {label}: {error}"))?;
                vec![(restored, kept)]
            }
            LinearStep::LinearFit { .. } | LinearStep::Background { .. } => return Ok(()),
        };
        // Where the step's mask covers, the stars keep their samples
        // from before it.
        let mask = program.masks.get(&id);
        let covered = mask.map(|mask| covered_by(mask, width, height));
        for (at, (image, made)) in results.into_iter().enumerate() {
            let channel = members[at];
            let name = &stars_names[at];
            let plane = step_channel(name, id);
            set(names, planes, plane.clone(), image.data.clone())?;
            let (image, made) = match (&covered, mask) {
                (Some(covered), Some(mask)) => {
                    let mixed = keep_covered(&image.data, &before[at].data, covered);
                    set(names, planes, plane.clone(), mixed.clone())?;
                    (
                        LinearImage::new(width, height, 1, mixed)?,
                        format!("{id}:mask:{}", mask.key),
                    )
                }
                _ => (image, made),
            };
            states.entry(name.clone()).or_default().push(ChannelState {
                step: id,
                plane,
                correction: false,
            });
            if let Some(track) = star_tracks[channel].as_mut() {
                track.replace(image, made);
            }
        }
        Ok(())
    }

    /// Runs a tool on one channel, joining the chain in hand when it can. Returns whether the step ran: a step that
    /// did not is not mixed through a mask, and takes out no stars.
    fn tool_on_input(&mut self, step: &LinearStep<R::Tool>, members: &[usize]) -> Result<bool> {
        #[allow(unused_variables)]
        let Run {
            program,
            frames,
            roles,
            channel_names,
            width,
            height,
            place,
            transforms,
            names,
            planes,
            tracks,
            star_tracks,
            states,
            starless,
            backgrounds,
            strengths,
            fits,
            tool_runs,
            group,
        } = self;
        #[allow(unused_variables)]
        let (program, frames, roles, channel_names, width, height, place) = (
            *program,
            *frames,
            *roles,
            *channel_names,
            *width,
            *height,
            *place,
        );
        #[allow(unused_variables)]
        let set = |names: &mut Vec<String>,
                   planes: &mut Vec<Vec<f32>>,
                   name: String,
                   samples: Vec<f32>| {
            set_plane(names, planes, (width, height), name, samples)
        };
        #[allow(unused_variables)]
        let position = |role: &StackColorRole| roles.iter().position(|other| other == role);
        #[allow(unused_variables)]
        let members = members.to_vec();
        let LinearStep::Tool {
            step: id,
            label,
            tool,
            shifted,
            ..
        } = step
        else {
            unreachable!("the step is of this kind")
        };
        let Some(tools) = program.tools.filter(|tools| tools.runs_tools()) else {
            return Ok(false);
        };
        let channel = members[0];
        let track = &mut tracks[channel];
        // A tool with a shifted second pass runs alone: its
        // result is the average of two runs.
        let chain = match tools.extend_chain(&track.chain, tool).filter(|_| !*shifted) {
            Some(chain) => chain,
            None => {
                track.settle();
                vec![tool.clone()]
            }
        };
        let source = &program.sources[&roles[channel]].0;
        let headers = tool_headers(
            &frames[channel].headers,
            program.sky.as_ref(),
            transforms[channel],
            track.on_grid,
        );
        let outcome = run_passes(
            tools,
            &ChainRun {
                chain: &chain,
                source,
                revision: &track.revision,
                deconvolution: track.deconvolution.as_deref(),
                image: &track.start,
                headers: &headers,
            },
            *shifted,
            label,
            program.progress,
        )?;
        if *shifted {
            // The average is no chain's result: what follows
            // starts from it.
            let id = outcome.ids.last().cloned().unwrap_or_default();
            track.replace(outcome.image, format!("{id}:shifted"));
        } else {
            track.chain = chain;
            track.last = outcome.ids.last().cloned();
            track.image = outcome.image;
        }
        let name = &channel_names[channel];
        let plane = step_channel(name, *id);
        let samples = if track.on_grid {
            track.image.data.clone()
        } else {
            place(channel, track.image.clone())?
        };
        set(names, planes, plane.clone(), samples)?;
        if let Some(stars) = outcome.stars {
            let stars = if track.on_grid {
                stars.data
            } else {
                place(channel, stars)?
            };
            set(names, planes, stars_channel(name), stars)?;
            // Each part the removal kept apart from the stars is a plane
            // beside them, placed as they are.
            for (made, part) in outcome.parts.into_parts() {
                let part = if track.on_grid {
                    part.data
                } else {
                    place(channel, part)?
                };
                set(names, planes, made_input(name, made), part)?;
            }
            starless.insert(name.clone(), plane.clone());
        }
        states.entry(name.clone()).or_default().push(ChannelState {
            step: *id,
            plane,
            correction: false,
        });
        tool_runs.push((roles[channel], tools.name(tool)));
        Ok(true)
    }

    /// Runs a tool on a group's channels combined into one color image. Returns whether the step ran: a step that
    /// did not is not mixed through a mask, and takes out no stars.
    fn tool_on_group(&mut self, step: &LinearStep<R::Tool>, members: &[usize]) -> Result<bool> {
        #[allow(unused_variables)]
        let Run {
            program,
            frames,
            roles,
            channel_names,
            width,
            height,
            place,
            transforms,
            names,
            planes,
            tracks,
            star_tracks,
            states,
            starless,
            backgrounds,
            strengths,
            fits,
            tool_runs,
            group,
        } = self;
        #[allow(unused_variables)]
        let (program, frames, roles, channel_names, width, height, place) = (
            *program,
            *frames,
            *roles,
            *channel_names,
            *width,
            *height,
            *place,
        );
        #[allow(unused_variables)]
        let set = |names: &mut Vec<String>,
                   planes: &mut Vec<Vec<f32>>,
                   name: String,
                   samples: Vec<f32>| {
            set_plane(names, planes, (width, height), name, samples)
        };
        #[allow(unused_variables)]
        let position = |role: &StackColorRole| roles.iter().position(|other| other == role);
        #[allow(unused_variables)]
        let members = members.to_vec();
        let LinearStep::Tool {
            step: id,
            roles: wanted,
            label,
            tool,
            shifted,
            ..
        } = step
        else {
            unreachable!("the step is of this kind")
        };
        let Some(tools) = program.tools.filter(|tools| tools.runs_tools()) else {
            return Ok(false);
        };
        if members.len() < 2 {
            return Ok(false);
        }
        // The group's chain in hand, or a new one on the group's
        // channels as they are now, registered. A tool with a
        // shifted second pass runs alone, as on one channel.
        let extended = group
            .as_ref()
            .filter(|track| !*shifted && track.roles == *wanted)
            .and_then(|track| tools.extend_chain(&track.chain, tool));
        let track = match (extended, group.take()) {
            (Some(chain), Some(mut track)) => {
                track.chain = chain;
                track
            }
            _ => {
                let mut images = Vec::new();
                for channel in &members {
                    let track = &tracks[*channel];
                    images.push(if track.on_grid {
                        track.image.clone()
                    } else {
                        LinearImage::new(width, height, 1, place(*channel, track.image.clone())?)?
                    });
                }
                let start = color_image(images)?;
                let source = format!(
                    "{label}:{}",
                    members
                        .iter()
                        .map(|channel| program.sources[&roles[*channel]].0.as_str())
                        .map(|source| source.trim_start_matches("mono:"))
                        .collect::<Vec<_>>()
                        .join("+")
                );
                let revision = members
                    .iter()
                    .map(|channel| tracks[*channel].group_part())
                    .collect::<Vec<_>>()
                    .join("+");
                GroupTrack {
                    roles: wanted.clone(),
                    source,
                    revision,
                    start,
                    chain: vec![tool.clone()],
                }
            }
        };
        // The group's channels are on the reference grid.
        let headers = tool_headers(
            &frames[members[0]].headers,
            program.sky.as_ref(),
            transforms[members[0]],
            true,
        );
        let outcome = run_passes(
            tools,
            &ChainRun {
                chain: &track.chain,
                source: &track.source,
                revision: &track.revision,
                deconvolution: None,
                image: &track.start,
                headers: &headers,
            },
            *shifted,
            label,
            program.progress,
        )?;
        let check = |image: &LinearImage, what: &str| -> Result<()> {
            if (image.width, image.height, image.channels) != (width, height, 3) {
                bail!(
                    "the tools of {label} gave {what} of {} x {} pixels with {} \
                     channel(s), and the picture is {width} x {height} pixels \
                     with three",
                    image.width,
                    image.height,
                    image.channels
                );
            }
            Ok(())
        };
        check(&outcome.image, "an image")?;
        if let Some(stars) = &outcome.stars {
            check(stars, "stars")?;
        }
        for (made, part) in outcome.parts.iter() {
            check(part, made.word())?;
        }
        // The average of shifted passes is no chain's result,
        // and what follows starts from it.
        let id_now = outcome.ids.last().cloned().unwrap_or_default();
        let id_now = if *shifted {
            format!("{id_now}:shifted")
        } else {
            id_now
        };
        for (at, channel) in members.iter().enumerate() {
            let name = &channel_names[*channel];
            let samples = color_channel(&outcome.image, at);
            let plane = step_channel(name, *id);
            set(names, planes, plane.clone(), samples.clone())?;
            if let Some(stars) = &outcome.stars {
                set(names, planes, stars_channel(name), color_channel(stars, at))?;
                for (made, part) in outcome.parts.iter() {
                    set(
                        names,
                        planes,
                        made_input(name, made),
                        color_channel(part, at),
                    )?;
                }
                starless.insert(name.clone(), plane.clone());
            }
            let member = &mut tracks[*channel];
            member.replace(LinearImage::new(width, height, 1, samples)?, id_now.clone());
            member.on_grid = true;
            states.entry(name.clone()).or_default().push(ChannelState {
                step: *id,
                plane,
                correction: false,
            });
            tool_runs.push((roles[*channel], tools.name(tool)));
        }
        *group = (!*shifted).then_some(track);
        Ok(true)
    }

    /// Deconvolves one channel with Seiza. Returns whether the step ran: a step that
    /// did not is not mixed through a mask, and takes out no stars.
    fn deconvolution(&mut self, step: &LinearStep<R::Tool>, members: &[usize]) -> Result<bool> {
        #[allow(unused_variables)]
        let Run {
            program,
            frames,
            roles,
            channel_names,
            width,
            height,
            place,
            transforms,
            names,
            planes,
            tracks,
            star_tracks,
            states,
            starless,
            backgrounds,
            strengths,
            fits,
            tool_runs,
            group,
        } = self;
        #[allow(unused_variables)]
        let (program, frames, roles, channel_names, width, height, place) = (
            *program,
            *frames,
            *roles,
            *channel_names,
            *width,
            *height,
            *place,
        );
        #[allow(unused_variables)]
        let set = |names: &mut Vec<String>,
                   planes: &mut Vec<Vec<f32>>,
                   name: String,
                   samples: Vec<f32>| {
            set_plane(names, planes, (width, height), name, samples)
        };
        #[allow(unused_variables)]
        let position = |role: &StackColorRole| roles.iter().position(|other| other == role);
        #[allow(unused_variables)]
        let members = members.to_vec();
        let LinearStep::Deconvolution {
            step: id,
            role,
            config,
            ..
        } = step
        else {
            unreachable!("the step is of this kind")
        };
        let Some(tools) = program.tools.filter(|tools| tools.runs_tools()) else {
            return Ok(false);
        };
        let channel = members[0];
        let label = channel_names[channel].clone();
        let track = &mut tracks[channel];
        if !track.chain.is_empty() || track.deconvolution.is_some() {
            track.settle();
        }
        let source = &program.sources[role].0;
        (program.progress)(&label, "Seiza deconvolution", 0.0);
        let frame = seiza_stacking::FitsFrame {
            image: track.image.clone(),
            ..frames[channel].clone()
        };
        let (restored, kept) = tools
            .deconvolve(*config, source, &track.revision, &frame)
            .map_err(|error| anyhow!("the deconvolution of {label}: {error}"))?;
        track.image = restored.clone();
        track.start = restored;
        track.chain.clear();
        track.deconvolution = Some(kept.clone());
        track.last = Some(kept);
        let plane = step_channel(&label, *id);
        let samples = if track.on_grid {
            track.image.data.clone()
        } else {
            place(channel, track.image.clone())?
        };
        set(names, planes, plane.clone(), samples)?;
        states.entry(label).or_default().push(ChannelState {
            step: *id,
            plane,
            correction: false,
        });
        Ok(true)
    }

    /// Fits each channel of a group to the group's reference. Returns whether the step ran: a step that
    /// did not is not mixed through a mask, and takes out no stars.
    fn linear_fit(&mut self, step: &LinearStep<R::Tool>, members: &[usize]) -> Result<bool> {
        #[allow(unused_variables)]
        let Run {
            program,
            frames,
            roles,
            channel_names,
            width,
            height,
            place,
            transforms,
            names,
            planes,
            tracks,
            star_tracks,
            states,
            starless,
            backgrounds,
            strengths,
            fits,
            tool_runs,
            group,
        } = self;
        #[allow(unused_variables)]
        let (program, frames, roles, channel_names, width, height, place) = (
            *program,
            *frames,
            *roles,
            *channel_names,
            *width,
            *height,
            *place,
        );
        #[allow(unused_variables)]
        let set = |names: &mut Vec<String>,
                   planes: &mut Vec<Vec<f32>>,
                   name: String,
                   samples: Vec<f32>| {
            set_plane(names, planes, (width, height), name, samples)
        };
        #[allow(unused_variables)]
        let position = |role: &StackColorRole| roles.iter().position(|other| other == role);
        #[allow(unused_variables)]
        let members = members.to_vec();
        let LinearStep::LinearFit {
            step: id,
            reference,
            ..
        } = step
        else {
            unreachable!("the step is of this kind")
        };
        let Some(anchor) = position(reference) else {
            return Ok(false);
        };
        // Every channel on the reference grid, where a pixel of
        // one is the same place in another.
        let mut on_grid = Vec::with_capacity(members.len());
        for channel in &members {
            let track = &mut tracks[*channel];
            track.settle();
            on_grid.push(if track.on_grid {
                track.image.data.clone()
            } else {
                place(*channel, track.image.clone())?
            });
        }
        let Some(at) = members.iter().position(|channel| *channel == anchor) else {
            return Ok(false);
        };
        let reference_samples = on_grid[at].clone();
        let fitted_to = tracks[anchor].group_part();
        for (samples, channel) in on_grid.into_iter().zip(&members) {
            let name = channel_names[*channel].clone();
            (program.progress)(&name, "Linear fit", 0.0);
            // The reference keeps its samples; a channel no
            // line fits keeps its own too.
            let fit = (*channel != anchor)
                .then(|| crate::linear_fit::fit_images(&samples, &reference_samples, width))
                .flatten();
            if let Some(fit) = &fit {
                fits.entry(name.clone()).or_default().push((*id, fit.gain));
            }
            let (samples, made) = match fit {
                Some(fit) => (
                    fit.apply(&samples),
                    format!(
                        "fit:{}",
                        // `sky`: the fit brings the channel's sky onto
                        // the reference's. A state fitted before that
                        // has another name.
                        short_digest(&format!(
                            "sky|{}|{fitted_to}",
                            tracks[*channel].group_part()
                        ))
                    ),
                ),
                None => (samples, tracks[*channel].group_part()),
            };
            let plane = step_channel(&name, *id);
            set(names, planes, plane.clone(), samples.clone())?;
            let track = &mut tracks[*channel];
            track.replace(LinearImage::new(width, height, 1, samples)?, made);
            track.on_grid = true;
            states.entry(name).or_default().push(ChannelState {
                step: *id,
                plane,
                correction: false,
            });
        }
        Ok(true)
    }

    /// Extracts the background of the channels given. Returns whether the step ran: a step that
    /// did not is not mixed through a mask, and takes out no stars.
    fn background(&mut self, step: &LinearStep<R::Tool>, members: &[usize]) -> Result<bool> {
        #[allow(unused_variables)]
        let Run {
            program,
            frames,
            roles,
            channel_names,
            width,
            height,
            place,
            transforms,
            names,
            planes,
            tracks,
            star_tracks,
            states,
            starless,
            backgrounds,
            strengths,
            fits,
            tool_runs,
            group,
        } = self;
        #[allow(unused_variables)]
        let (program, frames, roles, channel_names, width, height, place) = (
            *program,
            *frames,
            *roles,
            *channel_names,
            *width,
            *height,
            *place,
        );
        #[allow(unused_variables)]
        let set = |names: &mut Vec<String>,
                   planes: &mut Vec<Vec<f32>>,
                   name: String,
                   samples: Vec<f32>| {
            set_plane(names, planes, (width, height), name, samples)
        };
        #[allow(unused_variables)]
        let position = |role: &StackColorRole| roles.iter().position(|other| other == role);
        #[allow(unused_variables)]
        let members = members.to_vec();
        let LinearStep::Background {
            step: id,
            extraction,
            tool,
            reference,
            ..
        } = step
        else {
            unreachable!("the step is of this kind")
        };
        // Corrected in full: the strength is applied when the
        // states are blended.
        let full = StackBackgroundExtraction {
            strength: 1.0,
            ..extraction.clone()
        };
        let strength = extraction.strength as f32;
        // What the correction depends on: its settings and
        // every channel it fits, as they are now.
        let fitted_from = members
            .iter()
            .map(|channel| tracks[*channel].group_part())
            .collect::<Vec<_>>()
            .join("+");
        let key_of = |made_by: &str| -> Result<String> {
            Ok(short_digest(&format!(
                "{}|{fitted_from}{made_by}",
                serde_json::to_string(extraction)?
            )))
        };
        // A tool extracts the background of each channel
        // alone, in the channel's own frame.
        if let Some(tool) = tool {
            let Some(tools) = program.tools.filter(|tools| tools.runs_tools()) else {
                return Ok(false);
            };
            let mut made = Vec::with_capacity(members.len());
            for channel in &members {
                let label = &channel_names[*channel];
                let track = &mut tracks[*channel];
                // The tool starts a chain of its own, on the
                // channel as it is now.
                track.settle();
                let headers = tool_headers(
                    &frames[*channel].headers,
                    program.sky.as_ref(),
                    transforms[*channel],
                    track.on_grid,
                );
                let outcome = tools
                    .run_chain(
                        &ChainRun {
                            chain: std::slice::from_ref(tool),
                            source: &program.sources[&roles[*channel]].0,
                            revision: &track.revision,
                            deconvolution: None,
                            image: &track.image,
                            headers: &headers,
                        },
                        &|running, fraction| (program.progress)(label, running, fraction),
                    )
                    .map_err(|error| anyhow!("the background extraction of {label}: {error}"))?;
                if (
                    outcome.image.width,
                    outcome.image.height,
                    outcome.image.channels,
                ) != (track.image.width, track.image.height, 1)
                {
                    bail!(
                        "the background extraction of {label} gave an image of {} x \
                         {} pixels with {} channel(s)",
                        outcome.image.width,
                        outcome.image.height,
                        outcome.image.channels
                    );
                }
                tool_runs.push((roles[*channel], tools.name(tool)));
                made.push((outcome.image, outcome.ids.join("+")));
            }
            for (channel, (corrected, made_by)) in members.iter().zip(made) {
                let name = channel_names[*channel].clone();
                let track = &mut tracks[*channel];
                let plane = step_channel(&name, *id);
                let samples = if track.on_grid {
                    corrected.data.clone()
                } else {
                    place(*channel, corrected.clone())?
                };
                set(names, planes, plane.clone(), samples)?;
                let blended = blend(&track.image, &corrected, strength)?;
                let key = key_of(&format!("|tool:{made_by}"))?;
                track.replace(blended, format!("background:{key}"));
                states.entry(name).or_default().push(ChannelState {
                    step: *id,
                    plane,
                    correction: true,
                });
            }
            strengths.insert(*id, strength);
            return Ok(false);
        }
        // A reference image is on the picture's grid, so each
        // channel is fitted against it there.
        if let Some(reference) = reference {
            let Some(placed) = reference.placed.as_deref() else {
                bail!(
                    "the reference image {} was not placed on the picture",
                    reference.file.name
                );
            };
            if (placed.width, placed.height) != (width, height) {
                bail!(
                    "the reference image {} was placed on {} x {} pixels, and the \
                     picture is {width} x {height}",
                    reference.file.name,
                    placed.width,
                    placed.height
                );
            }
            // The kept plate solution places the reference, so
            // another solve of the same file is another result.
            let solution = reference
                .solution
                .as_ref()
                .map(|solution| short_digest(&solution.to_string()))
                .unwrap_or_default();
            let key = key_of(&format!(
                "|reference:{}:{solution}",
                reference.file.stamp.sha256
            ))?;
            for channel in &members {
                let name = channel_names[*channel].clone();
                let role = roles[*channel];
                if !tracks[*channel].on_grid {
                    let placed = place(*channel, tracks[*channel].image.clone())?;
                    let track = &mut tracks[*channel];
                    track.settle();
                    track.image = LinearImage::new(width, height, 1, placed)?;
                    track.start = track.image.clone();
                    track.on_grid = true;
                }
                let track = &mut tracks[*channel];
                let against = placed.plane(role);
                // Both are measured on the pixels both have.
                let missing: Vec<bool> = track
                    .image
                    .data
                    .iter()
                    .zip(&against)
                    .map(|(image, reference)| !(image.is_finite() && reference.is_finite()))
                    .collect();
                let fit = seiza_background::fit_background_against_reference(
                    &track.image.data,
                    &against,
                    width,
                    height,
                    1,
                    Some(&missing),
                    &extraction.config,
                )
                .map_err(|error| {
                    anyhow!(
                        "the background of {name} against the reference image {}: \
                         {error}",
                        reference.file.name
                    )
                })?;
                let mut corrected = track.image.clone();
                fit.correct_in_place_with_strength(
                    &mut corrected.data,
                    extraction.correction_mode,
                    1.0,
                )
                .map_err(|error| anyhow!("correcting the background of {name}: {error}"))?;
                backgrounds.push((role, fit));
                let plane = step_channel(&name, *id);
                set(names, planes, plane.clone(), corrected.data.clone())?;
                let blended = blend(&track.image, &corrected, strength)?;
                track.replace(blended, format!("background:{key}"));
                states.entry(name).or_default().push(ChannelState {
                    step: *id,
                    plane,
                    correction: true,
                });
            }
            strengths.insert(*id, strength);
            return Ok(false);
        }
        let key = key_of("")?;
        let mut corrected: Vec<LinearImage> = members
            .iter()
            .map(|channel| tracks[*channel].image.clone())
            .collect();
        let member_roles: Vec<StackColorRole> =
            members.iter().map(|channel| roles[*channel]).collect();
        // The regions a person drew are fractions of the
        // reference grid. A channel fitted in its own frame
        // takes them moved there, onto the same sky.
        let drawn: BTreeMap<StackColorRole, Vec<_>> = members
            .iter()
            .map(|channel| {
                let regions = &extraction.config.protected_regions;
                let track = &tracks[*channel];
                let regions = match transforms[*channel] {
                    Some(transform) if !track.on_grid && !regions.is_empty() => {
                        protected_regions_in_frame(
                            regions,
                            (width, height),
                            (track.image.width, track.image.height),
                            transform,
                        )
                    }
                    _ => regions.clone(),
                };
                (roles[*channel], regions)
            })
            .collect();
        let mut channels: Vec<(StackColorRole, &mut LinearImage)> = member_roles
            .iter()
            .copied()
            .zip(corrected.iter_mut())
            .collect();
        // Catalog protection needs a plate solve of the stack,
        // which Studio does not read yet, so no catalog region
        // is protected.
        correct_channel_backgrounds_in_frames(
            &mut channels,
            &full,
            |role| drawn.get(&role).cloned().unwrap_or_default(),
            |_| Vec::new(),
            |role, event| {
                if let BackgroundEvent::Corrected { fit, .. } = event {
                    backgrounds.push((role, fit.clone()));
                }
                Ok(())
            },
        )
        .map_err(anyhow::Error::msg)?;
        for (channel, corrected) in members.iter().zip(corrected) {
            let name = channel_names[*channel].clone();
            let track = &mut tracks[*channel];
            let plane = step_channel(&name, *id);
            let samples = if track.on_grid {
                corrected.data.clone()
            } else {
                place(*channel, corrected.clone())?
            };
            set(names, planes, plane.clone(), samples)?;
            let blended = blend(&track.image, &corrected, strength)?;
            track.replace(blended, format!("background:{key}"));
            states.entry(name).or_default().push(ChannelState {
                step: *id,
                plane,
                correction: true,
            });
        }
        strengths.insert(*id, strength);
        Ok(true)
    }

    /// Mixes a masked step's result with the samples from before it,
    /// `before`: where the mask covers, the channels keep those.
    fn keep_under_mask(
        &mut self,
        step: &LinearStep<R::Tool>,
        members: &[usize],
        mask: &StepMask,
        before: &[Vec<f32>],
    ) -> Result<()> {
        #[allow(unused_variables)]
        let Run {
            program,
            frames,
            roles,
            channel_names,
            width,
            height,
            place,
            transforms,
            names,
            planes,
            tracks,
            star_tracks,
            states,
            starless,
            backgrounds,
            strengths,
            fits,
            tool_runs,
            group,
        } = self;
        #[allow(unused_variables)]
        let (program, frames, roles, channel_names, width, height, place) = (
            *program,
            *frames,
            *roles,
            *channel_names,
            *width,
            *height,
            *place,
        );
        #[allow(unused_variables)]
        let set = |names: &mut Vec<String>,
                   planes: &mut Vec<Vec<f32>>,
                   name: String,
                   samples: Vec<f32>| {
            set_plane(names, planes, (width, height), name, samples)
        };
        #[allow(unused_variables)]
        let position = |role: &StackColorRole| roles.iter().position(|other| other == role);
        #[allow(unused_variables)]
        let members = members.to_vec();
        let covered = covered_by(mask, width, height);
        let id = step.id();
        for (at, channel) in members.iter().enumerate() {
            let name = channel_names[*channel].clone();
            let plane = step_channel(&name, id);
            let Some(index) = names.iter().position(|other| *other == plane) else {
                // The step made no plane for the channel: it did
                // not run on it.
                continue;
            };
            let mixed = keep_covered(&planes[index], &before[at], &covered);
            planes[index] = mixed.clone();
            // Stars the step took out where the mask covers stay
            // in the channel, so none are taken out there. The same holds
            // for each part the step kept apart from the stars.
            if starless.get(&name) == Some(&plane) {
                let taken_out = std::iter::once(crate::studio::Made::Stars)
                    .chain(crate::studio::Made::PARTS)
                    .map(|made| made_input(&name, made));
                for taken in taken_out {
                    let Some(at) = names.iter().position(|other| *other == taken) else {
                        continue;
                    };
                    for (sample, cover) in planes[at].iter_mut().zip(&covered) {
                        *sample *= 1.0 - cover;
                    }
                }
            }
            let track = &mut tracks[*channel];
            track.replace(
                LinearImage::new(width, height, 1, mixed)?,
                format!("{id}:mask:{}", mask.key),
            );
            track.on_grid = true;
        }
        Ok(())
    }

    /// Makes the stars this step took out an input from now on, named for
    /// the cache by the channel's state they were taken from.
    fn stars_become_inputs(&mut self, step: &LinearStep<R::Tool>, members: &[usize]) -> Result<()> {
        #[allow(unused_variables)]
        let Run {
            program,
            frames,
            roles,
            channel_names,
            width,
            height,
            place,
            transforms,
            names,
            planes,
            tracks,
            star_tracks,
            states,
            starless,
            backgrounds,
            strengths,
            fits,
            tool_runs,
            group,
        } = self;
        #[allow(unused_variables)]
        let (program, frames, roles, channel_names, width, height, place) = (
            *program,
            *frames,
            *roles,
            *channel_names,
            *width,
            *height,
            *place,
        );
        #[allow(unused_variables)]
        let set = |names: &mut Vec<String>,
                   planes: &mut Vec<Vec<f32>>,
                   name: String,
                   samples: Vec<f32>| {
            set_plane(names, planes, (width, height), name, samples)
        };
        #[allow(unused_variables)]
        let position = |role: &StackColorRole| roles.iter().position(|other| other == role);
        #[allow(unused_variables)]
        let members = members.to_vec();
        // The stars this step took out are an input from now on, named
        // for the cache by the channel's state they were taken from.
        let id = step.id();
        for channel in &members {
            let name = &channel_names[*channel];
            if starless.get(name) != Some(&step_channel(name, id)) {
                continue;
            }
            let Some(at) = names.iter().position(|other| *other == stars_channel(name)) else {
                continue;
            };
            let mut track = Track::new(
                LinearImage::new(width, height, 1, planes[at].clone())?,
                &format!("{}:stars", tracks[*channel].group_part()),
            );
            track.on_grid = true;
            star_tracks[*channel] = Some(track);
        }
        Ok(())
    }
}
/// Fills the saturated parts of `long`, a channel's stack, from the stack
/// of shorter exposures at `path`, registered to it. Returns what was done,
/// in words.
fn join_short_exposures(
    role: StackColorRole,
    long: &mut LinearImage,
    path: &Path,
    gpu: &GpuOptions,
) -> Result<String> {
    use crate::short_exposures::{join, NotJoined};
    let mut short = open_mono(path)?.image;
    let registration = register_channels((role, long), &[(role, &short)], gpu, |_, _| Ok(()))
        .map_err(anyhow::Error::msg)?
        .remove(0)
        .1;
    crate::empty_edges::leave_out(&mut short);
    let placed = place_on_reference(
        role,
        &short,
        (role, long.width, long.height),
        &registration,
        gpu,
    )
    .map_err(anyhow::Error::msg)?;
    let width = long.width;
    Ok(match join(&mut long.data, &placed.data, width) {
        Ok(joined) => format!(
            "{} of the stack filled, at {:.1} times its brightness; the stack now reaches {:.1} times as bright",
            crate::prepare::share_words(joined.share),
            joined.gain,
            joined.range
        ),
        Err(NotJoined::NotMatched) => {
            "not filled: the two stacks share too little light to match".to_string()
        }
        Err(NotJoined::NotShorter) => {
            "not filled: that stack is saturated as well, or is not of shorter exposures".to_string()
        }
    })
}

impl RegisteredChannels {
    /// Reads each channel stack, runs the program's steps on the channels
    /// in order, and places every result on the first stack's grid.
    ///
    /// The steps are the ones PSF Guard's color previews run: the code in
    /// `color_steps`. Registration is measured on the stacks as they came.
    /// A step runs on a channel in its own frame, before resampling, so the
    /// empty border a resample leaves is never fitted; a color group's tool
    /// runs on its channels registered, and what follows it for those
    /// channels runs on the grid.
    ///
    /// Every stack is held in memory while this runs, with each state it
    /// passes through. A mosaic too large for that needs these steps by
    /// tile.
    pub fn prepare<R: LinearTools>(
        stacks: &[(StackColorRole, &Path)],
        program: Option<&LinearProgram<'_, R>>,
        continuum: Option<&ChannelContinuum>,
        gpu: &GpuOptions,
    ) -> Result<Self> {
        Self::prepare_on(stacks, &[], None, &[], program, continuum, gpu)
    }

    /// Adds the channels of `other`, a further set of the picture's
    /// stacks prepared on this grid, that `renamed` gives a name in the
    /// picture: the set's own channels, with their states and what a tool
    /// made from them. `own` are those channels' roles. A plane `renamed`
    /// gives no name is left out: it is a channel of the first set that
    /// the further set was prepared with.
    pub fn absorb(
        &mut self,
        other: RegisteredChannels,
        own: &[StackColorRole],
        renamed: &dyn Fn(&str) -> Option<String>,
    ) -> Result<()> {
        if (other.shape.width, other.shape.height) != (self.shape.width, self.shape.height) {
            bail!(
                "a further set of stacks came out {} x {} pixels, and the picture is {} x {}",
                other.shape.width,
                other.shape.height,
                self.shape.width,
                self.shape.height
            );
        }
        for (name, plane) in other.names.iter().zip(other.planes) {
            if let Some(name) = renamed(name) {
                self.names.push(name);
                self.planes.push(plane);
            }
        }
        self.shape.channels = self.planes.len();
        self.placements.extend(
            other
                .placements
                .into_iter()
                .filter(|placement| own.contains(&placement.role)),
        );
        self.backgrounds.extend(
            other
                .backgrounds
                .into_iter()
                .filter(|(role, _)| own.contains(role)),
        );
        self.tools.extend(
            other
                .tools
                .into_iter()
                .filter(|(role, _)| own.contains(role)),
        );
        self.continuum.extend(
            other
                .continuum
                .into_iter()
                .filter(|(role, _)| own.contains(role)),
        );
        for (name, words) in other.short_exposures {
            if let Some(name) = renamed(&name) {
                self.short_exposures.push((name, words));
            }
        }
        for (name, words) in other.sums {
            if let Some(name) = renamed(&name) {
                self.sums.push((name, words));
            }
        }
        for (name, found) in other.empty_edges {
            if let Some(name) = renamed(&name) {
                self.empty_edges.push((name, found));
            }
        }
        for (channel, stars) in other.saturated {
            if let Some(channel) = renamed(&channel) {
                self.saturated.insert(channel, stars);
            }
        }
        for (channel, states) in other.states {
            let Some(channel) = renamed(&channel) else {
                continue;
            };
            let states = states
                .into_iter()
                .filter_map(|state| {
                    Some(ChannelState {
                        plane: renamed(&state.plane)?,
                        ..state
                    })
                })
                .collect();
            self.states.insert(channel, states);
        }
        for (channel, plane) in other.starless {
            if let (Some(channel), Some(plane)) = (renamed(&channel), renamed(&plane)) {
                self.starless.insert(channel, plane);
            }
        }
        for (step, strength) in other.strengths {
            self.strengths.entry(step).or_insert(strength);
        }
        for (channel, fits) in other.fits {
            if let Some(channel) = renamed(&channel) {
                self.fits.insert(channel, fits);
            }
        }
        Ok(())
    }

    /// As [`Self::prepare`], with every channel placed on the grid of the
    /// stack at `grid` when one is given, and on the first stack's
    /// otherwise. A further set of a picture's stacks is prepared on the
    /// first set's grid this way, so every input of the picture lines up.
    ///
    /// `comet_twins` gives, for a stack made on a comet, the stack of its
    /// channel made on the stars: see [`CometPlacement`]. It is read only
    /// with a `grid`. A stack with a twin is placed by it whether or not
    /// its headers record its comet.
    ///
    /// `stars` are the stars of some of the stacks, each in a file of its
    /// own ([`StarsFile`]): each is placed as its stack is, and is that
    /// channel's stars.
    pub fn prepare_on<R: LinearTools>(
        stacks: &[(StackColorRole, &Path)],
        stars: &[StarsFile<'_>],
        grid: Option<&Path>,
        comet_twins: &[Option<&Path>],
        program: Option<&LinearProgram<'_, R>>,
        continuum: Option<&ChannelContinuum>,
        gpu: &GpuOptions,
    ) -> Result<Self> {
        if stacks.is_empty() {
            bail!("a document needs at least one channel stack");
        }
        for (at, (role, _)) in stacks.iter().enumerate() {
            if stacks[..at].iter().any(|(other, _)| other == role) {
                bail!(
                    "two stacks are given for {}: a picture takes one stack per channel",
                    role.label()
                );
            }
        }
        let mut frames = stacks
            .iter()
            .map(|(_, path)| open_mono(path))
            .collect::<Result<Vec<_>>>()?;
        let roles: Vec<StackColorRole> = stacks.iter().map(|(role, _)| *role).collect();
        // A stack's saturated parts are filled from shorter exposures
        // before anything reads it.
        let mut joined_words: Vec<(String, String)> = Vec::new();
        for (frame, role) in frames.iter_mut().zip(&roles) {
            let Some((from, path)) = program.and_then(|program| program.short_exposures.get(role))
            else {
                continue;
            };
            let words = join_short_exposures(*role, &mut frame.image, path, gpu)
                .unwrap_or_else(|error| format!("not filled: {error:#}"));
            let from = crate::studio::input_label(from, None);
            joined_words.push((
                role_name(*role)?,
                format!("Saturated parts, from {from}: {words}"),
            ));
        }
        // A stack's empty edges are given no sample before anything reads
        // it, so every step and measurement leaves them out as it leaves
        // out the pixels registration does not reach. `zeroed` says which
        // stacks had zeros there: the tools ran on those zeros before, so
        // their kept results are not those of the stack as it is read now.
        let mut found_edges: Vec<Option<crate::empty_edges::EmptyEdges>> = vec![None; frames.len()];
        for ((frame, role), found) in frames.iter_mut().zip(&roles).zip(&mut found_edges) {
            if program.is_some_and(|program| program.keep_empty_edges.contains(role)) {
                continue;
            }
            *found = crate::empty_edges::leave_out(&mut frame.image);
        }
        let zeroed: Vec<bool> = found_edges
            .iter()
            .map(|found| found.is_some_and(|found| found.zeros > 0))
            .collect();
        // Whether a stack has pixels without a sample, its own or those
        // just found: what is taken from the stack has none there either.
        let holed: Vec<bool> = frames
            .iter()
            .map(|frame| frame.image.data.iter().any(|sample| sample.is_nan()))
            .collect();
        // The stars given in files of their own, by channel, each the size
        // of its channel's stack.
        let mut star_files: Vec<Option<(LinearImage, &str)>> =
            (0..roles.len()).map(|_| None).collect();
        for file in stars {
            let label = file.role.label();
            let Some(channel) = roles.iter().position(|role| *role == file.role) else {
                bail!(
                    "{} holds the stars of {label}, and the picture has no {label} stack to \
                     place them by",
                    file.path.display()
                );
            };
            if star_files[channel].is_some() {
                bail!("two files are given for the stars of {label}: a channel has one");
            }
            let image = open_mono(file.path)?.image;
            let stack = &frames[channel].image;
            if (image.width, image.height) != (stack.width, stack.height) {
                bail!(
                    "the stars in {} are {} x {} pixels: they must be the size of the {label} \
                     stack they were taken from, {} x {}",
                    file.path.display(),
                    image.width,
                    image.height,
                    stack.width,
                    stack.height
                );
            }
            star_files[channel] = Some((image, file.revision.as_str()));
        }
        // A stack whose stars are in a file of their own is starless, and
        // registration matches stars: it is measured with its stars added
        // back. A stack whose zeros at the edges were just left out is
        // measured with them filled at its sky level, so registration
        // still has a sample at every pixel that held one.
        let with_stars: Vec<Option<LinearImage>> = frames
            .iter()
            .zip(&star_files)
            .zip(&zeroed)
            .map(|((frame, stars), zeroed)| {
                if stars.is_none() && !zeroed {
                    return None;
                }
                let mut image = frame.image.clone();
                if *zeroed {
                    crate::empty_edges::fill(&mut image);
                }
                if let Some((stars, _)) = stars {
                    for (sample, star) in image.data.iter_mut().zip(&stars.data) {
                        *sample += *star;
                    }
                }
                Some(image)
            })
            .collect();
        // The grid is the first stack's, which is then not moved, or
        // another stack's, which every channel is registered to.
        let grid_path = grid;
        let grid = grid.map(open_mono).transpose()?;
        let images = || {
            roles.iter().copied().zip(
                frames
                    .iter()
                    .zip(&with_stars)
                    .map(|(frame, with_stars)| with_stars.as_ref().unwrap_or(&frame.image)),
            )
        };
        let mut placed_comets: Vec<Option<PlacedComet>> = vec![None; frames.len()];
        let (reference, registrations) = match &grid {
            Some(grid) => {
                let comets = CometPlacement::of(&frames, comet_twins)?;
                // A comet stack's stars are trails, so it is not
                // registered on them: it is placed by its twin's
                // registration.
                let every: Vec<PlacedStack<'_>> = images()
                    .zip(&frames)
                    .zip(&comets)
                    .filter(|(_, comet)| comet.is_none())
                    .map(|(((role, image), frame), _)| (role, image, frame))
                    .collect();
                let mut registered =
                    register_off_canvas((roles[0], &grid.image, grid), &every, gpu)?.into_iter();
                let mut registrations = Vec::with_capacity(frames.len());
                // The first measured nucleus on the grid, which the others
                // are moved onto.
                let mut first_measured: Option<(f64, f64)> = None;
                for (comet, placed) in comets.iter().zip(placed_comets.iter_mut()) {
                    registrations.push(match comet {
                        None => registered
                            .next()
                            .expect("an answer for every stack not made on a comet"),
                        Some(comet) => {
                            let (registration, comet) = comet.place(
                                roles[0],
                                &grid.image,
                                grid_path,
                                first_measured,
                                gpu,
                            )?;
                            if comet.measured && first_measured.is_none() {
                                first_measured = Some(comet.nucleus);
                            }
                            *placed = Some(comet);
                            Some(registration)
                        }
                    });
                }
                (
                    (roles[0], grid.image.width, grid.image.height),
                    registrations,
                )
            }
            None => {
                let every: Vec<PlacedStack<'_>> = images()
                    .zip(&frames)
                    .map(|((role, image), frame)| (role, image, frame))
                    .collect();
                let others = register_off_canvas(every[0], &every[1..], gpu)?;
                (
                    (roles[0], frames[0].image.width, frames[0].image.height),
                    std::iter::once(None).chain(others).collect(),
                )
            }
        };
        drop(grid);
        drop(with_stars);
        let (width, height) = (reference.1, reference.2);
        let placements: Vec<ChannelPlacement> = roles
            .iter()
            .zip(&registrations)
            .zip(placed_comets)
            .map(|((role, registration), comet)| ChannelPlacement {
                comet,
                role: *role,
                registration: registration
                    .as_ref()
                    .map(|registration| ChannelRegistration {
                        rms_error_pixels: registration.rms_error_pixels,
                        drift_pixels: registration.drift_pixels,
                        matched_stars: registration.matched_stars,
                    }),
            })
            .collect();
        // Places one channel's image, in the channel's own frame, on the
        // reference grid. An image of another size than the channel's stack
        // is refused: the registration is the stack's.
        let place = |channel: usize, mut image: LinearImage| -> Result<Vec<f32>> {
            let stack = &frames[channel].image;
            if (image.width, image.height, image.channels) != (stack.width, stack.height, 1) {
                bail!(
                    "{} came back as {} x {} pixels with {} channel(s), and its stack is \
                     {} x {} pixels with one",
                    roles[channel].label(),
                    image.width,
                    image.height,
                    image.channels,
                    stack.width,
                    stack.height
                );
            }
            // What is taken from a stack, such as its stars or a tool's
            // result kept from an earlier run, has the stack's empty
            // edges.
            if holed[channel] {
                crate::empty_edges::copy_onto(stack, &mut image);
            }
            match &registrations[channel] {
                None => Ok(image.data),
                Some(registration) => {
                    Ok(
                        place_on_reference(roles[channel], &image, reference, registration, gpu)
                            .map_err(anyhow::Error::msg)?
                            .data,
                    )
                }
            }
        };

        let channel_names = roles
            .iter()
            .map(|role| role_name(*role))
            .collect::<Result<Vec<_>, _>>()?;
        let mut names = channel_names.clone();
        let mut planes = Vec::new();
        for (channel, frame) in frames.iter().enumerate() {
            planes.push(place(channel, frame.image.clone())?);
        }
        // The stars a star removal took out of each channel, as an input
        // a later step runs on, from when they are taken out, and the
        // stars given in a file of their own, from the start. On the
        // reference grid.
        let mut star_tracks: Vec<Option<Track<R::Tool>>> = (0..roles.len()).map(|_| None).collect();
        for (channel, stars) in star_files.into_iter().enumerate() {
            let Some((image, revision)) = stars else {
                continue;
            };
            let samples = place(channel, image)?;
            set_plane(
                &mut names,
                &mut planes,
                (width, height),
                stars_channel(&channel_names[channel]),
                samples.clone(),
            )?;
            let mut track = Track::new(LinearImage::new(width, height, 1, samples)?, revision);
            track.on_grid = true;
            star_tracks[channel] = Some(track);
        }
        let tracks: Vec<Track<R::Tool>> = frames
            .iter()
            .zip(&roles)
            .zip(&zeroed)
            .map(|((frame, role), zeroed)| {
                let revision = program
                    .and_then(|program| program.sources.get(role))
                    .map_or("", |(_, revision)| revision.as_str());
                // The tools' results are kept by the stack's revision.
                // Those of a stack read with zeros at its edges are not
                // those of the stack read without them.
                if *zeroed {
                    Track::new(frame.image.clone(), &format!("{revision}:empty-edges"))
                } else {
                    Track::new(frame.image.clone(), revision)
                }
            })
            .collect();
        let mut states: BTreeMap<String, Vec<ChannelState>> = BTreeMap::new();
        let mut starless = BTreeMap::new();
        let mut backgrounds = Vec::new();
        let mut strengths = BTreeMap::new();
        let mut fits: BTreeMap<String, Vec<(uuid::Uuid, f32)>> = BTreeMap::new();
        let mut tool_runs = Vec::new();
        let group: Option<GroupTrack<R::Tool>> = None;

        let transforms: Vec<Option<seiza_stacking::SimilarityTransform>> = registrations
            .iter()
            .map(|registration| {
                registration
                    .as_ref()
                    .map(|registration| registration.transform)
            })
            .collect();
        if let Some(program) = program {
            let mut run = Run {
                program,
                frames: &frames,
                roles: &roles,
                channel_names: &channel_names,
                width,
                height,
                place: &place,
                transforms: &transforms,
                names,
                planes,
                tracks,
                star_tracks,
                states,
                starless,
                backgrounds,
                strengths,
                fits,
                tool_runs,
                group,
            };
            for step in &program.steps {
                run.run_step(step)?;
            }
            Run {
                names,
                planes,
                states,
                starless,
                backgrounds,
                strengths,
                fits,
                tool_runs,
                ..
            } = run;
        }

        let mut prepared = Self {
            shape: ImageShape {
                width,
                height,
                channels: planes.len(),
            },
            planes,
            names,
            placements,
            backgrounds,
            tools: tool_runs,
            continuum: Vec::new(),
            sums: Vec::new(),
            short_exposures: joined_words,
            empty_edges: channel_names
                .iter()
                .zip(&found_edges)
                .filter_map(|(name, found)| Some((name.clone(), (*found)?)))
                .collect(),
            saturated: BTreeMap::new(),
            states,
            starless,
            strengths,
            fits,
        };
        if let Some(continuum) = continuum {
            prepared.subtract_continuum(continuum, &roles, &channel_names, &|channel, image| {
                place(channel, image)
            })?;
        }
        if let Some(program) = program {
            for sum in &program.sums {
                prepared.sum_lines(sum, &roles, &channel_names)?;
            }
        }
        prepared.shape.channels = prepared.planes.len();
        Ok(prepared)
    }

    /// Makes one sum of lines an input: each line in its last linear
    /// state, brought to one level and added at its weight
    /// ([`crate::line_sum`]). A sum that cannot be made, such as one whose
    /// line measures as flat, is left out, and [`Self::sums`] says why.
    fn sum_lines(
        &mut self,
        sum: &LineSum,
        roles: &[StackColorRole],
        channel_names: &[String],
    ) -> Result<()> {
        let name_of = |role: &StackColorRole| {
            roles
                .iter()
                .position(|other| other == role)
                .map(|at| channel_names[at].clone())
        };
        let Some(names) = sum
            .lines
            .iter()
            .map(name_of)
            .collect::<Option<Vec<String>>>()
        else {
            return Ok(());
        };
        let Some(level) = sum.lines.iter().position(|role| *role == sum.level) else {
            return Ok(());
        };
        let Some(images) = names
            .iter()
            .map(|name| self.last_state(name))
            .collect::<Option<Vec<LinearImage>>>()
        else {
            return Ok(());
        };
        let mut skip = |why: String| {
            self.sums
                .push((sum.name.clone(), format!("not made: {why}")));
            Ok(())
        };
        let how = if sum.weights.is_some() {
            "weights set by hand"
        } else {
            "weights measured"
        };
        // Luminance, red, green and blue are fitted to the stack the sum
        // is named for, and weighted for the least noise.
        let kind = {
            use crate::studio::InputName;
            crate::line_sum::Kind::of(names[level].role_and_number().0)
        };
        if kind == Some(crate::line_sum::Kind::Broadband) {
            use crate::line_sum::{
                fitted, hold_under_brightest, least_noise_weights, noise_of_sum, shares, sum_fitted,
            };
            let width = self.shape.width;
            let mut fits = Vec::with_capacity(images.len());
            for (at, (image, name)) in images.iter().zip(&names).enumerate() {
                let stack = (at != level).then_some(image.data.as_slice());
                match fitted(stack, &images[level].data, width) {
                    Some(fit) => fits.push(fit),
                    None => {
                        return skip(format!(
                            "{} cannot be matched to {}",
                            crate::studio::input_label(name, None),
                            crate::studio::input_label(&names[level], None)
                        ));
                    }
                }
            }
            let weights = match &sum.weights {
                Some(weights) => match shares(weights) {
                    Some(weights) => weights,
                    None => return skip("every weight is 0".to_string()),
                },
                None => least_noise_weights(&fits),
            };
            let stacks: Vec<&[f32]> = images.iter().map(|image| image.data.as_slice()).collect();
            let mut samples = sum_fitted(&stacks, &fits, &weights);
            hold_under_brightest(&mut samples, &images[level].data);
            let words = names
                .iter()
                .zip(&weights)
                .map(|(name, weight)| {
                    format!("{} {weight:.2}", crate::studio::input_label(name, None))
                })
                .collect::<Vec<_>>()
                .join(", ");
            // How the sum's noise compares with the stack it is named for.
            let noise = noise_of_sum(&fits, &weights) / fits[level].noise;
            let words = format!(
                "{words}; its noise is {noise:.2} of {}'s",
                crate::studio::input_label(&names[level], None)
            );
            set_plane(
                &mut self.names,
                &mut self.planes,
                (self.shape.width, self.shape.height),
                sum.name.clone(),
                samples,
            )?;
            self.sums
                .push((sum.name.clone(), format!("{words}; {how}")));
            return Ok(());
        }
        let mut measured = Vec::with_capacity(images.len());
        for (image, name) in images.iter().zip(&names) {
            match crate::line_sum::measure(&image.data, self.shape.width) {
                Some(line) => measured.push(line),
                None => {
                    return skip(format!(
                        "{} has no light to measure",
                        crate::studio::input_label(name, None)
                    ));
                }
            }
        }
        let weights = match &sum.weights {
            Some(weights) => match crate::line_sum::shares(weights) {
                Some(weights) => weights,
                None => return skip("every weight is 0".to_string()),
            },
            None => crate::line_sum::measured_weights(&measured),
        };
        let lines: Vec<&[f32]> = images.iter().map(|image| image.data.as_slice()).collect();
        let samples = crate::line_sum::sum(&lines, &measured, &weights, level);
        // Each line by the name its input has in the tree, in the order
        // the step's weights are listed.
        let place = |name: &str| {
            crate::line_sum::LINES
                .iter()
                .position(|(line, _)| *line == name)
                .unwrap_or(usize::MAX)
        };
        let mut said: Vec<(usize, String)> = names
            .iter()
            .zip(&weights)
            .zip(&measured)
            .map(|((name, weight), line)| {
                (
                    place(name),
                    format!(
                        "{} {weight:.2} (signal over noise {:.0})",
                        crate::studio::input_label(name, None),
                        line.signal_over_noise()
                    ),
                )
            })
            .collect();
        said.sort_by_key(|(place, _)| *place);
        let words = said
            .into_iter()
            .map(|(_, words)| words)
            .collect::<Vec<_>>()
            .join(", ");
        set_plane(
            &mut self.names,
            &mut self.planes,
            (self.shape.width, self.shape.height),
            sum.name.clone(),
            samples,
        )?;
        self.sums
            .push((sum.name.clone(), format!("{words}; {how}")));
        Ok(())
    }

    /// Continuum subtraction, with the steps PSF Guard's color previews
    /// run: the continuum under each line is fitted on the stacks as they
    /// came, which still have the stars the fit measures, and then
    /// subtracted from the line in its last linear state.
    fn subtract_continuum(
        &mut self,
        continuum: &ChannelContinuum,
        roles: &[StackColorRole],
        channel_names: &[String],
        place: &dyn Fn(usize, LinearImage) -> Result<Vec<f32>>,
    ) -> Result<()> {
        use crate::color::ContinuumColors;
        use seiza_stacking::{
            ContinuumClippingOrigin, ContinuumFitOutcome, ContinuumSource, ContinuumSources,
            ContinuumTransfer,
        };
        if continuum.config.mode == ContinuumMode::Off {
            return Ok(());
        }
        let (width, height) = (self.shape.width, self.shape.height);
        let image = |samples: Vec<f32>| LinearImage::new(width, height, 1, samples);
        for (line, role) in roles.iter().enumerate() {
            let Some(settings) = continuum.config.lines.get(role) else {
                continue;
            };
            // Star colors need two broadband stacks under the line. With one,
            // the line has one scale.
            let has = |wanted: &StackColorRole| roles.contains(wanted);
            let color = continuum.config.color.filter(|color| {
                color.colors == ContinuumColors::Galaxy || color.references(*role).iter().all(has)
            });
            let wanted = match &color {
                Some(color) => color.references(*role),
                None if *role == StackColorRole::Oiii => {
                    vec![StackColorRole::Green, StackColorRole::Blue]
                }
                None => vec![StackColorRole::Red],
            };
            let Some(references) = wanted
                .iter()
                .map(|wanted| roles.iter().position(|other| other == wanted))
                .collect::<Option<Vec<usize>>>()
            else {
                let missing = if color.is_some() {
                    "not subtracted: a galaxy's colors need the R, G and B stacks"
                } else {
                    "not subtracted: the broadband channel under it is missing"
                };
                self.continuum.push((*role, missing.to_string()));
                continue;
            };
            let all: Vec<usize> = std::iter::once(line).chain(references).collect();
            // The stars are measured in the line and the two stacks their
            // weights are for. A galaxy's third stack gives its color alone.
            let inputs: Vec<usize> = all.iter().copied().take(3).collect();
            // Each stack's clipping map, which its stacker recorded, or else
            // the stars measured as saturated in its pixels with what a
            // person painted over them, which Seiza is told was measured:
            // a mask either way, and the revision that names it.
            let mut masks: Vec<Option<Vec<u8>>> = Vec::with_capacity(inputs.len());
            let mut revisions: Vec<(String, ContinuumClippingOrigin)> =
                Vec::with_capacity(inputs.len());
            for input in &inputs {
                let name = &channel_names[*input];
                let mapped = continuum.clipping.get(&roles[*input]).and_then(|map| {
                    let placed = place(*input, map.clone()).ok()?;
                    // A map of another size is not this stack's.
                    if placed.len() != width * height {
                        return None;
                    }
                    Some(
                        placed
                            .iter()
                            .map(|value| u8::from(!value.is_finite() || *value > 0.0))
                            .collect::<Vec<u8>>(),
                    )
                });
                if let Some(mask) = mapped {
                    masks.push(Some(mask));
                    revisions.push((
                        format!("clipping:{name}"),
                        ContinuumClippingOrigin::Producer,
                    ));
                    continue;
                }
                if !self.saturated.contains_key(name) {
                    let stars =
                        crate::saturated_stars::measure(&image(self.planes[*input].clone())?);
                    self.saturated.insert(name.clone(), stars);
                }
                let touch_ups = continuum.touch_ups.get(name).map_or(&[][..], Vec::as_slice);
                masks.push(Some(crate::saturated_stars::mask(
                    width,
                    height,
                    &self.saturated[name],
                    touch_ups,
                )));
                // The revision names the mask, touch-ups included.
                revisions.push((
                    format!(
                        "{}:{name}:{}",
                        crate::saturated_stars::MEASUREMENT,
                        crate::prepare::short_digest(
                            &serde_json::to_string(touch_ups).unwrap_or_default()
                        )
                    ),
                    ContinuumClippingOrigin::Measured,
                ));
            }
            let source = |at: usize| {
                let input = inputs[at];
                ContinuumSource {
                    name: channel_names[input].clone(),
                    revision: format!("studio:{}", channel_names[input]),
                    transfer: ContinuumTransfer::Linear,
                    saturation: continuum.config.saturation.get(&roles[input]).copied(),
                    clipping_revision: Some(revisions[at].0.clone()),
                    clipping_origin: revisions[at].1,
                }
            };
            let sources = ContinuumSources {
                width,
                height,
                narrowband: source(0),
                references: (1..inputs.len()).map(source).collect(),
            };
            let stacked: Vec<LinearImage> = inputs
                .iter()
                .map(|input| image(self.planes[*input].clone()))
                .collect::<Result<_, _>>()?;
            let borrowed: Vec<&LinearImage> = stacked[1..].iter().collect();
            let mask_slices: Vec<Option<&[u8]>> =
                masks.iter().map(|mask| mask.as_deref()).collect();
            // The inputs must agree on their stars: all starless, or all
            // with their stars, or the line keeps or loses the stars of its
            // references.
            let starless: Vec<bool> = all
                .iter()
                .map(|input| self.names.contains(&stars_channel(&channel_names[*input])))
                .collect();
            if starless.iter().any(|&one| one) && !starless.iter().all(|&one| one) {
                self.continuum.push((
                    *role,
                    "not subtracted: remove the stars of the line and of its references alike"
                        .to_string(),
                ));
                continue;
            }
            // The fit measures the stars of the stacks either way. When the
            // line is subtracted starless, no star can keep a core or halo,
            // so Seiza's check of the stars' profiles is reported and does
            // not refuse the fit.
            let mut config = continuum.config.clone();
            if starless[0] {
                config.photometry.target = seiza_stacking::ContinuumTarget::Starless;
            }
            let outcome = fit_continuum_line(
                &stacked[0],
                &borrowed,
                &sources,
                &mask_slices,
                &config,
                settings,
                role.label(),
            )
            .map_err(|error| anyhow!("the continuum of {}: {error}", role.label()))?;
            if let Some(color) = color {
                // Seiza's checks choose the stars. Its own weights, which
                // cannot be negative, are not used.
                let diagnostics = match outcome {
                    ContinuumFitOutcome::Fitted { plan } => plan.diagnostics,
                    ContinuumFitOutcome::Skipped { diagnostics, .. } => Some(diagnostics),
                };
                let positions: Vec<[f64; 2]> = diagnostics
                    .iter()
                    .flat_map(|diagnostics| &diagnostics.stars)
                    .filter(|star| {
                        matches!(
                            star.rejection,
                            None | Some(seiza_stacking::ContinuumSkipReason::Outlier)
                        )
                    })
                    .map(|star| [star.x, star.y])
                    .collect();
                let words = match self.subtract_by_color(
                    *role,
                    &color,
                    &continuum.config,
                    &all,
                    roles,
                    channel_names,
                    &positions,
                )? {
                    Ok(words) if starless[0] => format!("subtracted starless, {words}"),
                    Ok(words) => format!("subtracted with its stars, {words}"),
                    Err(reason) => format!("not subtracted: {reason}"),
                };
                self.continuum.push((*role, words));
                continue;
            }
            let plan = match outcome {
                ContinuumFitOutcome::Fitted { plan } => plan,
                ContinuumFitOutcome::Skipped { detail, .. } => {
                    self.continuum
                        .push((*role, format!("not subtracted: {detail}")));
                    continue;
                }
            };
            // Each input in its last linear state.
            let latest: Vec<LinearImage> = inputs
                .iter()
                .zip(&stacked)
                .map(|(input, stacked)| {
                    self.last_state(&channel_names[*input])
                        .unwrap_or_else(|| stacked.clone())
                })
                .collect();
            let state = if starless[0] {
                "starless"
            } else {
                "with its stars"
            };
            let from_references: Vec<&LinearImage> = latest[1..].iter().collect();
            let residual =
                seiza_stacking::subtract_continuum(&latest[0], &from_references, &sources, &plan)
                    .map_err(|error| anyhow!("the continuum of {}: {error}", role.label()))?;
            self.names.push(line_channel(&channel_names[line]));
            self.planes.push(residual.data);
            self.continuum.push((
                *role,
                format!(
                    "subtracted {state}, weights {}",
                    plan.coefficients
                        .iter()
                        .map(|weight| format!("{weight:.3}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
        Ok(())
    }

    /// Subtracts the continuum from the line `role` by color and adds the
    /// result as its line channel. `inputs` are the line and its broadband
    /// channels, and `positions` the field stars to measure in them as they
    /// were stacked. Returns what was done, or why nothing was, in words for
    /// the run's report.
    #[allow(clippy::too_many_arguments)]
    fn subtract_by_color(
        &mut self,
        role: StackColorRole,
        color: &crate::color::ColorContinuum,
        config: &EmissionProcessing,
        inputs: &[usize],
        roles: &[StackColorRole],
        channel_names: &[String],
        positions: &[[f64; 2]],
    ) -> Result<std::result::Result<String, String>> {
        use crate::color::ContinuumColors;
        use crate::color_continuum::{fit_stars, subtract, Broadband};
        fn broadband<'a>(
            images: &'a [LinearImage],
            inputs: &[usize],
            roles: &[StackColorRole],
        ) -> Broadband<'a> {
            let of = |role: StackColorRole| {
                let at = inputs.iter().position(|input| roles[*input] == role)?;
                images.get(at)
            };
            Broadband {
                red: of(StackColorRole::Red),
                green: of(StackColorRole::Green),
                blue: of(StackColorRole::Blue),
            }
        }
        let (width, height) = (self.shape.width, self.shape.height);
        let stacked = inputs
            .iter()
            .map(|input| LinearImage::new(width, height, 1, self.planes[*input].clone()))
            .collect::<Result<Vec<_>, _>>()?;
        let photometry = &config.photometry;
        let stars = fit_stars(
            role,
            &stacked[0],
            broadband(&stacked, inputs, roles),
            positions,
            seiza_stacking::ApertureGeometry::new(
                photometry.aperture_radius,
                photometry.annulus_inner,
                photometry.annulus_outer,
            ),
        );
        if let Some(stars) = &stars
            && stars.left > config.fit.max_fractional_error
            && color.colors == ContinuumColors::Stars
        {
            return Ok(Err(format!(
                "the weights that fit the stars best leave {:.0}% of their light in the line",
                stars.left * 100.0
            )));
        }
        let stars = stars.filter(|stars| stars.left <= config.fit.max_fractional_error);
        // Each input in its last linear state.
        let latest: Vec<LinearImage> = inputs
            .iter()
            .zip(stacked)
            .map(|(input, stacked)| self.last_state(&channel_names[*input]).unwrap_or(stacked))
            .collect();
        let line = match subtract(
            role,
            &latest[0],
            broadband(&latest, inputs, roles),
            color,
            stars.as_ref(),
        ) {
            Ok(line) => line,
            Err(reason) => return Ok(Err(reason)),
        };
        let (first, second) = if role == StackColorRole::Oiii {
            ("G", "B")
        } else {
            ("R", "G")
        };
        let star_words = stars.map(|stars| {
            format!(
                "star colors: weights {first} {:.3}, {second} {:.3} from {} stars, {:.1}% of their light left",
                stars.weights[0],
                stars.weights[1],
                stars.used,
                stars.left * 100.0
            )
        });
        let mut words = match &line.galaxy {
            None => star_words.unwrap_or_default(),
            Some(galaxy) => {
                let [red, middle, blue] = galaxy.thirds.map(|fit| fit.slope);
                format!(
                    "galaxy colors: slopes {red:.2} in the reddest third, {middle:.2} in the middle and {blue:.2} in the bluest, over {:.1}% of the picture; around it {}",
                    galaxy.covered * 100.0,
                    star_words.unwrap_or_else(|| "the scale of the galaxy's edge".to_string())
                )
            }
        };
        if color.strength != 1.0 {
            words.push_str(&format!("; strength {:.0}%", color.strength * 100.0));
        }
        self.names.push(line_channel(&channel_names[inputs[0]]));
        self.planes.push(line.image.data);
        Ok(Ok(words))
    }

    /// One channel in its last linear state, on the reference grid: after
    /// the last Linear step that changed it, with a background correction
    /// there blended in by `strength`; as stacked when no step changed it.
    /// `None` for a channel the store does not hold.
    pub fn last_state_at(&self, channel: &str, strength: f32) -> Option<LinearImage> {
        let states = self.states.get(channel);
        let Some(last) = states.and_then(|states| states.last()) else {
            return self.plane(channel);
        };
        let after = self.plane(&last.plane)?;
        if !last.correction || strength >= 1.0 {
            return Some(after);
        }
        let states = states.expect("a last state has its list");
        let before = match states.len().checked_sub(2) {
            Some(at) => self.plane(&states[at].plane)?,
            None => self.plane(channel)?,
        };
        blend(&before, &after, strength).ok()
    }

    /// One channel in its last linear state, as the Linear steps left it:
    /// with a last background correction at the strength its step ran at.
    /// What a store bakes from the channel, such as its stretched plane or
    /// a line with its continuum subtracted, is made from this.
    pub fn last_state(&self, channel: &str) -> Option<LinearImage> {
        let strength = self
            .states
            .get(channel)
            .and_then(|states| states.last())
            .and_then(|last| self.strengths.get(&last.step))
            .copied()
            .unwrap_or(1.0);
        self.last_state_at(channel, strength)
    }
}

impl RegisteredChannels {
    /// One channel as stacked, on the reference grid.
    pub fn stacked(&self, role: StackColorRole) -> Option<LinearImage> {
        let name = role_name(role).ok()?;
        let plane = self.names.iter().position(|other| *other == name)?;
        LinearImage::new(
            self.shape.width,
            self.shape.height,
            1,
            self.planes[plane].clone(),
        )
        .ok()
    }

    /// Sample matching RGB positions before and after calibration without
    /// copying three full planes. Prefer isolated stars when available.
    pub(crate) fn comparison_samples(&self) -> Option<Vec<[f32; 3]>> {
        let rgb = ["red", "green", "blue"];
        let indices = |suffix: &str| {
            rgb.iter()
                .map(|name| {
                    let wanted = format!("{name}{suffix}");
                    self.names.iter().position(|n| *n == wanted)
                })
                .collect::<Option<Vec<_>>>()
        };
        let planes = indices("@stars").or_else(|| indices(""))?;
        let (w, h) = (self.shape.width, self.shape.height);
        if w == 0 || h == 0 {
            return None;
        }
        let mut samples = Vec::with_capacity(320 * 240);
        let stride = (w / 960).min(h / 720).max(1);
        for y in 0..240 {
            for x in 0..320 {
                let px = (w / 2 + x * stride).saturating_sub(160 * stride).min(w - 1);
                let py = (h / 2 + y * stride).saturating_sub(120 * stride).min(h - 1);
                samples.push(std::array::from_fn(|c| self.planes[planes[c]][py * w + px]));
            }
        }
        Some(samples)
    }

    /// One plane by its name, such as `red@tools`, on the reference grid.
    pub fn plane(&self, name: &str) -> Option<LinearImage> {
        let plane = self.names.iter().position(|other| other == name)?;
        LinearImage::new(
            self.shape.width,
            self.shape.height,
            1,
            self.planes[plane].clone(),
        )
        .ok()
    }

    /// Adds a plane under a new name. Returns whether `samples` is the
    /// grid's size and the name is free.
    pub fn add_plane(&mut self, name: &str, samples: Vec<f32>) -> bool {
        if samples.len() != self.shape.width * self.shape.height
            || self.names.iter().any(|other| other == name)
        {
            return false;
        }
        self.names.push(name.to_string());
        self.planes.push(samples);
        self.shape.channels = self.planes.len();
        true
    }

    /// Replaces one plane's samples. Returns whether the plane exists and
    /// `samples` is its size.
    pub fn replace_plane(&mut self, name: &str, samples: Vec<f32>) -> bool {
        let Some(plane) = self.names.iter().position(|other| other == name) else {
            return false;
        };
        if self.planes[plane].len() != samples.len() {
            return false;
        }
        self.planes[plane] = samples;
        true
    }

    /// Scales one channel so that its light is `gain` times what it was as
    /// stacked, in every state: as stacked, after its tools, its stars, and
    /// with its background corrected. Color calibration's gains are applied
    /// this way, so every state of red, green and blue has the balance
    /// calibration measured on the stacks.
    ///
    /// A Linear fit multiplied the channel's states from its step on by a
    /// gain of its own, which set a balance by the channels' levels. Those
    /// states are multiplied by `gain` over the fit's gain, so calibration
    /// adjusts the balance after the fit: the fit's gain is taken back out
    /// and its offset, which levels the sky, stays.
    pub fn scale_channel(&mut self, role: StackColorRole, gain: f32) {
        let Ok(name) = role_name(role) else {
            return;
        };
        let state = format!("{name}@");
        let fitted = self.fitted_gains(&name);
        for (plane, plane_name) in self.planes.iter_mut().zip(&self.names) {
            if *plane_name == name || plane_name.starts_with(&state) {
                let by = gain / fitted.get(plane_name).copied().unwrap_or(1.0);
                for sample in plane.iter_mut() {
                    *sample *= by;
                }
            }
        }
    }

    /// Each state of red as a suffix of its planes' names, such as `@stars`,
    /// with the planes of red, green and blue that hold it. Fails, naming
    /// the state, when one channel has a state the others lack: a step that
    /// ran on some of the three.
    fn rgb_states(&self) -> Result<Vec<[usize; 3]>, String> {
        let names = [
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ]
        .map(|role| role_name(role).unwrap_or_default());
        let suffixes = |channel: &str| -> BTreeSet<String> {
            self.names
                .iter()
                .filter_map(|plane| plane.strip_prefix(channel))
                .filter(|suffix| suffix.is_empty() || suffix.starts_with('@'))
                .map(str::to_string)
                .collect()
        };
        let red = suffixes(&names[0]);
        if red.is_empty() {
            return Err("the picture has no red".into());
        }
        for channel in &names[1..] {
            if let Some(odd) = suffixes(channel).symmetric_difference(&red).next() {
                return Err(format!(
                    "a step changed some of red, green and blue but not all three ({})",
                    if odd.is_empty() {
                        "as stacked"
                    } else {
                        odd.as_str()
                    }
                ));
            }
        }
        Ok(red
            .iter()
            .map(|suffix| {
                names.each_ref().map(|channel| {
                    let plane = format!("{channel}{suffix}");
                    self.names
                        .iter()
                        .position(|other| *other == plane)
                        .expect("every channel has the suffix")
                })
            })
            .collect())
    }

    /// Whether every state of red, green and blue has the same state of
    /// the other two, as [`Self::carry_rgb_into`] needs. The error says
    /// which state is missing.
    pub fn rgb_states_match(&self) -> Result<(), String> {
        self.rgb_states().map(|_| ())
    }

    /// Carries red, green and blue from the camera's channels into
    /// `space` through `matrix`, by rows, in every state: what a color
    /// calibration through the filters' curves does after its gains
    /// ([`seiza_compose::apply_color_matrix`]). A color outside the space
    /// loses saturation and keeps its brightness. Changes nothing and says
    /// why when the states of the three do not match.
    pub fn carry_rgb_into(
        &mut self,
        matrix: [[f32; 3]; 3],
        space: seiza_compose::space::WorkingSpace,
    ) -> Result<(), String> {
        for [red, green, blue] in self.rgb_states()? {
            let mut rgb: Vec<f32> = self.planes[red]
                .iter()
                .zip(&self.planes[green])
                .zip(&self.planes[blue])
                .flat_map(|((r, g), b)| [*r, *g, *b])
                .collect();
            seiza_compose::apply_color_matrix(&mut rgb, matrix, space)
                .map_err(|error| error.to_string())?;
            for (channel, plane) in [red, green, blue].into_iter().enumerate() {
                for (sample, pixel) in self.planes[plane].iter_mut().zip(rgb.as_chunks::<3>().0) {
                    *sample = pixel[channel];
                }
            }
        }
        Ok(())
    }

    /// For the channel `name`, the gain Linear fits gave each of its planes
    /// that holds the channel after a fit: the product of the fits that ran
    /// by then. A plane from before every fit is not listed.
    fn fitted_gains(&self, name: &str) -> BTreeMap<String, f32> {
        let mut gains = BTreeMap::new();
        let (Some(fits), Some(states)) = (self.fits.get(name), self.states.get(name)) else {
            return gains;
        };
        // The gain by each state, in the order the steps ran.
        let mut gain = 1.0_f32;
        let mut after: BTreeMap<&str, f32> = BTreeMap::new();
        for state in states {
            if let Some((_, fit)) = fits.iter().find(|(step, _)| *step == state.step) {
                gain *= fit;
            }
            after.insert(state.plane.as_str(), gain);
        }
        let last = gain;
        // The stars a tool took out have the gain of the state they were
        // taken from; the stacked plane has none.
        let stars_gain = self
            .starless
            .get(name)
            .and_then(|plane| after.get(plane.as_str()).copied())
            .unwrap_or(1.0);
        let stars = stars_channel(name);
        let prefix = format!("{name}@");
        for plane in &self.names {
            if !plane.starts_with(&prefix) {
                continue;
            }
            let by = match after.get(plane.as_str()) {
                Some(by) => *by,
                None if *plane == stars || plane.starts_with(&format!("{stars}@")) => stars_gain,
                // A part kept apart from the stars left with them.
                None if plane.is_star_part() => stars_gain,
                // Any other plane is made from the channel's last state.
                None => last,
            };
            if by != 1.0 {
                gains.insert(plane.clone(), by);
            }
        }
        gains
    }
}

impl RegisteredChannels {
    /// Gives the sky of `channels` the level it has in `anchor`, in every
    /// state that still has a sky: as stacked, and after each Linear step.
    /// A channel's stars have no sky and are left alone.
    ///
    /// Color calibration's gains scale each channel's sky with it, so
    /// without this the sky takes the color of the largest gain. The sky's
    /// level is the median of a sample of the plane. A state is levelled
    /// with the anchor after the same step; an anchor that the step did not
    /// change lends its level as stacked.
    pub fn level_sky(&mut self, anchor: StackColorRole, channels: &[StackColorRole]) {
        let median = |plane: &[f32]| -> Option<f32> {
            let step = (plane.len() / 500_000).max(1);
            let mut sample: Vec<f32> = plane
                .iter()
                .step_by(step)
                .copied()
                .filter(|value| value.is_finite())
                .collect();
            if sample.is_empty() {
                return None;
            }
            let middle = sample.len() / 2;
            sample.select_nth_unstable_by(middle, f32::total_cmp);
            Some(sample[middle])
        };
        let Ok(anchor) = role_name(anchor) else {
            return;
        };
        let plane_of = |this: &Self, name: &str| this.names.iter().position(|other| other == name);
        let anchor_after = |this: &Self, step: Option<uuid::Uuid>| -> String {
            step.and_then(|step| {
                this.states
                    .get(&anchor)?
                    .iter()
                    .find(|state| state.step == step)
                    .map(|state| state.plane.clone())
            })
            .unwrap_or_else(|| anchor.clone())
        };
        for role in channels {
            let Ok(name) = role_name(*role) else { continue };
            let mut wanted: Vec<(String, Option<uuid::Uuid>)> = vec![(name.clone(), None)];
            wanted.extend(
                self.states
                    .get(&name)
                    .into_iter()
                    .flatten()
                    .map(|state| (state.plane.clone(), Some(state.step))),
            );
            for (plane_name, step) in wanted {
                let Some(level) = plane_of(self, &anchor_after(self, step))
                    .and_then(|plane| median(&self.planes[plane]))
                else {
                    continue;
                };
                let Some(plane) = plane_of(self, &plane_name) else {
                    continue;
                };
                let Some(own) = median(&self.planes[plane]) else {
                    continue;
                };
                for sample in self.planes[plane].iter_mut() {
                    *sample += level - own;
                }
            }
        }
    }
}

/// `stacked` blended toward `corrected` by `strength`: Seiza's background
/// correction at that strength, which changes each sample in proportion.
fn blend(stacked: &LinearImage, corrected: &LinearImage, strength: f32) -> Result<LinearImage> {
    if strength >= 1.0 {
        return Ok(corrected.clone());
    }
    let data = stacked
        .data
        .iter()
        .zip(&corrected.data)
        .map(|(a, b)| a + (b - a) * strength)
        .collect();
    Ok(LinearImage::new(
        stacked.width,
        stacked.height,
        stacked.channels,
        data,
    )?)
}

/// How a stack made on a comet is placed on a picture's grid.
///
/// Its stars are trails, so it cannot be registered on them. It is placed
/// as its *twin*, the stack of the same channel made on the stars from the
/// same frames, which shares its pixels. Channels taken at different times
/// hold the comet at different places, so each comet is first moved to
/// where it was at the first comet stack's moment, by the motion its
/// headers record ([`StackedComet::motion`]). A stack without a recorded
/// motion is placed as its twin.
///
/// A stack made by another program, such as PixInsight's CometAlignment,
/// has no header cards for its comet. Its nucleus is measured in its pixels
/// ([`find_nucleus`]), and it is moved so that its nucleus lands on the
/// first such stack's: channels taken at different times then show one
/// comet. The line the comet drew across its twin is not known, so only
/// the nucleus is marked.
pub struct CometPlacement<'a> {
    twin: &'a Path,
    /// Where the stack's headers put the comet, or where its nucleus was
    /// measured, in the stack's own pixels.
    comet: StackedComet,
    /// How far to move the comet, in the stack's pixels.
    shift: (f64, f64),
    /// Whether the nucleus was measured in the stack's pixels, because its
    /// headers do not record it.
    measured: bool,
}

impl<'a> CometPlacement<'a> {
    /// The placement of each of `frames` made on a comet that `twins`
    /// gives a twin for, at the moment of the first of them with a motion.
    /// A stack whose headers do not record its comet has its nucleus
    /// measured; one whose nucleus cannot be found is an error.
    fn of(
        frames: &[seiza_stacking::FitsFrame],
        twins: &[Option<&'a Path>],
    ) -> Result<Vec<Option<CometPlacement<'a>>>> {
        let comets: Vec<Option<(StackedComet, bool, &Path)>> = frames
            .iter()
            .enumerate()
            .map(|(at, frame)| {
                let Some(twin) = twins.get(at).copied().flatten() else {
                    return Ok(None);
                };
                if let Some(comet) = StackedComet::from_cards(&frame.headers) {
                    return Ok(Some((comet, false, twin)));
                }
                let nucleus = find_nucleus(&frame.image).with_context(|| {
                    format!(
                        "no comet could be found in the stack made on the comet that is \
                         placed by {}: its headers do not say where the comet is, and no \
                         coma stands out of its sky",
                        twin.display()
                    )
                })?;
                Ok(Some((StackedComet::of(nucleus, []), true, twin)))
            })
            .collect::<Result<_>>()?;
        let moment = comets
            .iter()
            .flatten()
            .find_map(|(comet, _, _)| comet.motion.map(|motion| motion.julian_date));
        Ok(comets
            .into_iter()
            .map(|comet| {
                comet.map(|(comet, measured, twin)| CometPlacement {
                    twin,
                    comet,
                    shift: comet
                        .motion
                        .zip(moment)
                        .map_or((0.0, 0.0), |(motion, moment)| motion.shift_to(moment)),
                    measured,
                })
            })
            .collect())
    }

    /// The comet stack's registration on `grid`: the move to the common
    /// moment, then the twin's registration. A twin that is the grid's own
    /// stack is not moved. With it, where the comet lands on the grid.
    ///
    /// A stack whose nucleus was measured is moved so that the nucleus
    /// lands at `onto`, the first such stack's nucleus on the grid, when
    /// one is given.
    fn place(
        &self,
        grid_role: StackColorRole,
        grid: &LinearImage,
        grid_path: Option<&Path>,
        onto: Option<(f64, f64)>,
        gpu: &GpuOptions,
    ) -> Result<(seiza_stacking::RegistrationResult, PlacedComet)> {
        let twin = open_mono(self.twin)?;
        let twin_registration = if grid_path == Some(self.twin) {
            None
        } else {
            let mut registered = register_channels(
                (grid_role, grid),
                &[(grid_role, &twin.image)],
                gpu,
                |_, _| Ok(()),
            )
            .map_err(anyhow::Error::msg)?;
            Some(registered.remove(0).1)
        };
        let shift = match onto.filter(|_| self.measured) {
            // The point of the stack the twin's registration takes to
            // `onto`, less the nucleus.
            Some((x, y)) => {
                let (to_x, to_y) = match &twin_registration {
                    Some(registration) => registration.transform.inverse_apply(x, y),
                    None => (x, y),
                };
                (to_x - self.comet.nucleus.0, to_y - self.comet.nucleus.1)
            }
            None => self.shift,
        };
        let moved = seiza_stacking::SimilarityTransform {
            scale: 1.0,
            rotation_radians: 0.0,
            translation_x: shift.0,
            translation_y: shift.1,
        };
        let transform = match &twin_registration {
            Some(registration) => moved.then(registration.transform),
            None => moved,
        };
        let (center_x, center_y) = (
            twin.image.width as f64 / 2.0,
            twin.image.height as f64 / 2.0,
        );
        let (placed_x, placed_y) = transform.apply(center_x, center_y);
        // The path is in the twin's pixels, which the twin's registration
        // places; the nucleus moves with the comet stack.
        let on_twin = |(x, y): (f64, f64)| match &twin_registration {
            Some(registration) => registration.transform.apply(x, y),
            None => (x, y),
        };
        let comet = PlacedComet {
            nucleus: transform.apply(self.comet.nucleus.0, self.comet.nucleus.1),
            path: self.comet.path.iter().copied().map(on_twin).collect(),
            measured: self.measured,
        };
        let registration = seiza_stacking::RegistrationResult {
            transform,
            matched_stars: twin_registration
                .as_ref()
                .map_or(0, |registration| registration.matched_stars),
            rms_error_pixels: twin_registration
                .as_ref()
                .map_or(0.0, |registration| registration.rms_error_pixels),
            drift_pixels: (placed_x - center_x).hypot(placed_y - center_y),
            // A polynomial is fitted to the twin's stars; the comet moves
            // by the similarity alone.
            warp: None,
        };
        Ok((registration, comet))
    }
}

/// The longest side, in pixels, of the binned copy of a comet stack that
/// [`find_nucleus`] searches whole.
const NUCLEUS_SEARCH_SIDE: usize = 2048;

/// Where the nucleus is in `image`, a stack made on a comet whose headers
/// do not record it: the brightest coma in the stack, by Seiza's
/// [`seiza_stacking::locate_nucleus`]. In a stack made on a comet the
/// stars are trails, which rejection mostly removes, so the coma is what
/// stands out of the sky. The whole stack is searched binned to at most
/// [`NUCLEUS_SEARCH_SIDE`] pixels a side, then the nucleus is measured
/// again at full size around what that found. `None` when no peak stands
/// above the sky.
fn find_nucleus(image: &LinearImage) -> Option<(f64, f64)> {
    let longest = image.width.max(image.height);
    let factor = longest.div_ceil(NUCLEUS_SEARCH_SIDE).max(1);
    let binned = if factor > 1 {
        std::borrow::Cow::Owned(image.binned(factor as u32).ok()?)
    } else {
        std::borrow::Cow::Borrowed(image)
    };
    let centre = (binned.width as f64 / 2.0, binned.height as f64 / 2.0);
    let rough = seiza_stacking::locate_nucleus(&binned, centre, centre.0.hypot(centre.1))?;
    if factor == 1 {
        return Some(rough);
    }
    // Binned pixel x is centred on pixel factor x + (factor - 1) / 2.
    let scale = factor as f64;
    let near = (
        rough.0 * scale + (scale - 1.0) / 2.0,
        rough.1 * scale + (scale - 1.0) / 2.0,
    );
    seiza_stacking::locate_nucleus(image, near, 2.0 * scale).or(Some(near))
}

/// A channel's stack: the image to register it by, and its file.
type PlacedStack<'a> = (
    StackColorRole,
    &'a LinearImage,
    &'a seiza_stacking::FitsFrame,
);

/// Registers stacks on the stars of `reference`. A stack fused on the
/// reference's canvas has the same sky at every pixel, so it needs no
/// registration and has none in the result.
fn register_off_canvas(
    reference: PlacedStack<'_>,
    stacks: &[PlacedStack<'_>],
    gpu: &GpuOptions,
) -> anyhow::Result<Vec<Option<seiza_stacking::RegistrationResult>>> {
    let known = |stack: &seiza_stacking::FitsFrame| {
        crate::shared_canvas::on_one_canvas(
            (
                &reference.2.headers,
                (reference.2.image.width, reference.2.image.height),
            ),
            (&stack.headers, (stack.image.width, stack.image.height)),
        )
    };
    let off: Vec<(StackColorRole, &LinearImage)> = stacks
        .iter()
        .filter(|(_, _, stack)| !known(stack))
        .map(|(role, image, _)| (*role, *image))
        .collect();
    let mut registered = if off.is_empty() {
        Vec::new()
    } else {
        register_channels((reference.0, reference.1), &off, gpu, |_, _| Ok(()))
            .map_err(anyhow::Error::msg)?
    }
    .into_iter();
    Ok(stacks
        .iter()
        .map(|(_, _, stack)| {
            (!known(stack)).then(|| registered.next().expect("one for each stack registered").1)
        })
        .collect())
}

fn open_mono(path: &Path) -> Result<seiza_stacking::FitsFrame> {
    let frame = crate::image_io::open_linear_frame(path)
        .with_context(|| format!("reading {}", path.display()))?;
    if frame.image.channels != 1 {
        bail!(
            "{} has {} channels; a channel stack has one",
            path.display(),
            frame.image.channels
        );
    }
    Ok(frame)
}

impl RegionReader for RegisteredChannels {
    fn shape(&self) -> ImageShape {
        self.shape
    }

    fn domain(&self) -> Domain {
        Domain::Linear
    }

    fn peak_bytes(&self, region: Region) -> u64 {
        (region.width as u64)
            .saturating_mul(region.height as u64)
            .saturating_mul(self.shape.channels as u64)
            .saturating_mul(size_of::<f32>() as u64)
    }

    fn read(&self, region: Region) -> Result<Vec<f32>, StudioError> {
        region.check(self.shape)?;
        let channels = self.shape.channels;
        let mut samples = vec![0.0; region.width * region.height * channels];
        for (channel, plane) in self.planes.iter().enumerate() {
            for row in 0..region.height {
                let start = (region.y + row) * self.shape.width + region.x;
                let source = &plane[start..start + region.width];
                let out = &mut samples[row * region.width * channels..];
                for (column, &value) in source.iter().enumerate() {
                    out[column * channels + channel] = value;
                }
            }
        }
        Ok(samples)
    }
}

#[cfg(test)]
impl RegisteredChannels {
    /// Channels of one level each, as stacked, for the tests.
    pub(crate) fn flat_for_tests(
        width: usize,
        height: usize,
        channels: &[(StackColorRole, f32)],
    ) -> Self {
        Self {
            shape: ImageShape {
                width,
                height,
                channels: channels.len(),
            },
            planes: channels
                .iter()
                .map(|(_, level)| vec![*level; width * height])
                .collect(),
            names: channels
                .iter()
                .map(|(role, _)| role_name(*role).expect("a role with a name"))
                .collect(),
            placements: Vec::new(),
            backgrounds: Vec::new(),
            tools: Vec::new(),
            continuum: Vec::new(),
            sums: Vec::new(),
            short_exposures: Vec::new(),
            empty_edges: Vec::new(),
            saturated: BTreeMap::new(),
            states: BTreeMap::new(),
            starless: BTreeMap::new(),
            strengths: BTreeMap::new(),
            fits: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool reads the plate solution of the pixels it is given: the
    /// grid's for an image on the grid, and that carried back through the
    /// channel's registration for an image in a moved channel's own frame.
    #[test]
    fn a_tool_is_given_the_plate_solution_of_its_own_pixels() {
        use seiza_fits::HeaderValue;
        let sky =
            seiza::Wcs::from_center_scale_rotation((83.8, -5.4), (500.0, 400.0), 2.0, 12.0, false);
        let read = |cards: &[(String, HeaderValue)]| {
            let card = |key: &str| cards.iter().find(|(name, _)| name == key).map(|(_, v)| v);
            seiza::Wcs::from_fits_values(
                |key| card(key).and_then(HeaderValue::as_f64),
                |key| card(key).and_then(|value| value.as_str().map(str::to_owned)),
            )
        };
        // The stack's file records a solution of its own, and other cards.
        let own = seiza::Wcs::from_center_scale_rotation((10.0, 20.0), (5.0, 5.0), 1.0, 0.0, false);
        let mut file: Vec<(String, HeaderValue)> = vec![
            ("FILTER".into(), HeaderValue::String("Ha".into())),
            ("A_ORDER".into(), HeaderValue::Integer(2)),
            ("A_0_2".into(), HeaderValue::Float(1e-7)),
        ];
        file.extend(tool_headers(&[], Some(&own), None, true));
        assert!(read(&file).is_some());
        let moved = seiza_stacking::SimilarityTransform {
            scale: 1.002,
            rotation_radians: 0.01,
            translation_x: 14.5,
            translation_y: -9.25,
        };
        let same_sky = |left: (f64, f64), right: (f64, f64)| {
            (left.0 - right.0).abs() < 1e-7 && (left.1 - right.1).abs() < 1e-7
        };

        // Without a solution of the picture, a stack in its own frame keeps
        // its file's cards, and one moved onto another stack's grid loses
        // them: they place the sky as the stack lay before it was moved.
        assert_eq!(tool_headers(&file, None, None, true), file);
        assert_eq!(tool_headers(&file, None, Some(moved), false), file);
        let on_another_grid = tool_headers(&file, None, Some(moved), true);
        assert!(read(&on_another_grid).is_none());
        assert_eq!(
            on_another_grid,
            [("FILTER".to_string(), HeaderValue::String("Ha".into()))]
        );

        // On the grid, the picture's solution replaces the file's.
        for moved in [None, Some(moved)] {
            let cards = tool_headers(&file, Some(&sky), moved, true);
            let found = read(&cards).expect("a plate solution");
            assert!(same_sky(
                found.pixel_to_world(120.0, 340.0),
                sky.pixel_to_world(120.0, 340.0)
            ));
            assert!(cards.iter().any(|(key, _)| key == "FILTER"));
            assert!(!cards.iter().any(|(key, _)| key.starts_with("A_")));
        }

        // In a moved channel's own frame, a pixel is on the sky where the
        // grid's solution puts the pixel it is moved to.
        let cards = tool_headers(&file, Some(&sky), Some(moved), false);
        let found = read(&cards).expect("a plate solution");
        let (x, y) = moved.apply(120.0, 340.0);
        assert!(same_sky(
            found.pixel_to_world(120.0, 340.0),
            sky.pixel_to_world(x, y)
        ));
        assert!(!same_sky(
            found.pixel_to_world(120.0, 340.0),
            sky.pixel_to_world(120.0, 340.0)
        ));

        assert!(is_plate_solution_card("crval1"));
        assert!(is_plate_solution_card("CD2_1"));
        assert!(is_plate_solution_card("BP_1_0"));
        for kept in ["CREATOR", "A_SCALE", "CDATE", "PCOUNT", "BPIX1", "DATE-OBS"] {
            assert!(!is_plate_solution_card(kept), "{kept}");
        }
    }

    /// A sky levelled before a camera matrix is not level after it: the
    /// matrix keeps each channel's mean but mixes the others' noise and
    /// faint stars into it, and the level is the median. Levelled again,
    /// the three medians agree.
    #[test]
    fn a_sky_levelled_again_after_the_matrix_is_gray() {
        use seiza_compose::space::WorkingSpace;
        use StackColorRole::{Blue, Green, Red};
        let (width, height) = (200, 200);
        let mut channels = RegisteredChannels::flat_for_tests(
            width,
            height,
            &[(Red, 0.0), (Green, 0.0), (Blue, 0.0)],
        );
        // A neutral sky with noise, and faint stars in every channel.
        let mut state = 7_u64;
        let mut uniform = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 40) as f32 / (1_u64 << 24) as f32
        };
        for plane in &mut channels.planes {
            for (pixel, value) in plane.iter_mut().enumerate() {
                let star = if pixel % 7 == 0 { 0.004 } else { 0.0 };
                let noise = (0..4).map(|_| uniform()).sum::<f32>() - 2.0;
                *value = 0.002 + 0.003 * noise + star;
            }
        }
        channels.level_sky(Green, &[Red, Blue]);
        let median = |channels: &RegisteredChannels, name: &str| {
            let mut data = channels.plane(name).unwrap().data;
            data.sort_by(f32::total_cmp);
            data[data.len() / 2]
        };
        // A matrix like a fit to astronomical RGB filters: rows sum to 1.
        let matrix = [[0.72, 0.32, -0.04], [0.05, 1.0, -0.05], [0.0, -0.1, 1.1]];
        channels
            .carry_rgb_into(matrix, WorkingSpace::Rec2020)
            .unwrap();
        let apart = |channels: &RegisteredChannels| {
            let levels = ["red", "green", "blue"].map(|name| median(channels, name));
            levels.iter().copied().fold(f32::MIN, f32::max)
                - levels.iter().copied().fold(f32::MAX, f32::min)
        };
        assert!(apart(&channels) > 1e-5, "{}", apart(&channels));
        channels.level_sky(Green, &[Red, Blue]);
        assert!(apart(&channels) < 1e-6, "{}", apart(&channels));
    }

    #[test]
    fn red_green_and_blue_are_carried_into_a_space_in_every_state() {
        use seiza_compose::space::WorkingSpace;
        use StackColorRole::{Blue, Green, Red};
        let mut channels =
            RegisteredChannels::flat_for_tests(4, 2, &[(Red, 0.2), (Green, 0.4), (Blue, 0.6)]);
        // A second red stack is a channel of its own, which the matrix
        // leaves alone.
        assert!(channels.add_plane("red.2", vec![0.9; 8]));
        for (name, value) in [
            ("red@stars", 0.1),
            ("green@stars", 0.3),
            ("blue@stars", 0.5),
        ] {
            assert!(channels.add_plane(name, vec![value; 8]));
        }
        // Red and green trade places: every row sums to 1, as a fitted
        // matrix's does, so gray stays gray.
        let swap = [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        channels.carry_rgb_into(swap, WorkingSpace::Srgb).unwrap();
        let all = |name: &str| channels.plane(name).unwrap().data;
        assert!(all("red").iter().all(|value| *value == 0.4));
        assert!(all("green").iter().all(|value| *value == 0.2));
        assert!(all("blue").iter().all(|value| *value == 0.6));
        assert!(all("red@stars").iter().all(|value| *value == 0.3));
        assert!(all("green@stars").iter().all(|value| *value == 0.1));
        assert!(all("red.2").iter().all(|value| *value == 0.9));

        // A step that changed red alone leaves no green and blue to mix
        // its state with: nothing changes, and the reason names the state.
        assert!(channels.add_plane("red@tools", vec![0.7; 8]));
        let why = channels.rgb_states_match().unwrap_err();
        assert!(why.contains("@tools"), "{why}");
        assert_eq!(channels.carry_rgb_into(swap, WorkingSpace::Srgb), Err(why));
        assert!(channels
            .plane("red")
            .unwrap()
            .data
            .iter()
            .all(|value| *value == 0.4));
    }

    /// A field of stars `offset` pixels across and down from where the
    /// first field has them, with a little noise, and a comet's coma at
    /// `comet` when given.
    fn field(offset: (f64, f64), comet: Option<(f64, f64)>) -> LinearImage {
        let (width, height) = (480usize, 360usize);
        let mut state = 7u32;
        let mut noise = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        let stars: Vec<(f64, f64, f32)> = (0..70u32)
            .map(|at| {
                let x = 20.0 + f64::from((at * 97) % 440);
                let y = 20.0 + f64::from((at * 61 + at * at * 7) % 320);
                (x, y, 0.2 + (at % 5) as f32 * 0.1)
            })
            .collect();
        let mut data = vec![0.05f32; width * height];
        for (at, sample) in data.iter_mut().enumerate() {
            let (x, y) = ((at % width) as f64, (at / width) as f64);
            *sample += noise() * 0.002;
            if comet.is_none() {
                for (star_x, star_y, peak) in &stars {
                    let distance =
                        (x - star_x - offset.0).powi(2) + (y - star_y - offset.1).powi(2);
                    if distance < 36.0 {
                        *sample += peak * (-distance / (2.0 * 1.4 * 1.4)).exp() as f32;
                    }
                }
            }
            if let Some((comet_x, comet_y)) = comet {
                let distance = (x - comet_x).powi(2) + (y - comet_y).powi(2);
                *sample += 0.6 * (-distance / (2.0 * 4.0 * 4.0)).exp() as f32;
            }
        }
        LinearImage::new(width, height, 1, data).unwrap()
    }

    fn write(path: &Path, image: &LinearImage, comet: Option<StackedComet>) {
        let cards: Vec<seiza_fits::WriteHeaderCard> = comet
            .iter()
            .flat_map(StackedComet::cards)
            .map(|(key, value)| seiza_fits::WriteHeaderCard::new(&key, value))
            .collect();
        seiza_fits::write_f32_image(
            path,
            image.width,
            image.height,
            seiza_fits::F32ImageData::Mono(&image.data),
            &cards,
        )
        .unwrap();
    }

    /// Where a plane is brightest. A resample leaves the edges it does not
    /// cover without samples.
    fn peak(plane: &[f32], width: usize) -> (usize, usize) {
        let at = plane
            .iter()
            .enumerate()
            .filter(|(_, sample)| sample.is_finite())
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        (at % width, at / width)
    }

    /// Green was binned 2×2 and moved from red, which is 1×1: both planes
    /// are on red's grid, with the brightest star in one place.
    #[test]
    fn a_binned_channel_opens_on_the_unbinned_reference() {
        let folder = tempfile::tempdir().unwrap();
        let (red, green) = (
            folder.path().join("red.fits"),
            folder.path().join("green.fits"),
        );
        let mut unbinned = field((0.0, 0.0), None);
        let mut moved = field((4.0, 2.0), None);
        let marked = (241usize, 181usize);
        for (image, (x, y)) in [
            (&mut unbinned, marked),
            (&mut moved, (marked.0 + 4, marked.1 + 2)),
        ] {
            let width = image.width;
            for row in y - 3..=y + 3 {
                for column in x - 3..=x + 3 {
                    let square = (row.abs_diff(y).pow(2) + column.abs_diff(x).pow(2)) as f32;
                    image.data[row * width + column] += 3.0 * (-square / 4.0).exp();
                }
            }
        }
        write(&red, &unbinned, None);
        write(&green, &moved.binned(2).unwrap(), None);
        let channels = [
            (StackColorRole::Red, red.as_path()),
            (StackColorRole::Green, green.as_path()),
        ];
        let placed = RegisteredChannels::prepare::<crate::prepare::NoTools>(
            &channels,
            None,
            None,
            &GpuOptions::cpu(),
        )
        .unwrap();
        assert_eq!((placed.shape.width, placed.shape.height), (480, 360));
        for plane in &placed.planes {
            let (x, y) = peak(plane, placed.shape.width);
            assert!(
                x.abs_diff(marked.0) <= 1 && y.abs_diff(marked.1) <= 1,
                "the star is at {x}, {y}"
            );
        }
    }

    /// Comet stacks another program made record nothing of their comet.
    /// Each nucleus is found in its stack's pixels, the stack is placed by
    /// its channel's star stack, and green's comet, which moved between
    /// the channels, is moved onto red's.
    #[test]
    fn comet_stacks_without_comet_headers_are_lined_up_on_their_nuclei() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        let red_comet_at = (200.0, 150.0);
        // In green's own pixels: the comet moved 13 across and 4 up, and
        // green's field is 3 across and 2 down from red's.
        let green_comet_at = (213.0 + 3.0, 146.0 + 2.0);
        write(&path("red.fits"), &field((0.0, 0.0), None), None);
        write(&path("green.fits"), &field((3.0, 2.0), None), None);
        write(
            &path("red-comet.fits"),
            &field((0.0, 0.0), Some(red_comet_at)),
            None,
        );
        write(
            &path("green-comet.fits"),
            &field((3.0, 2.0), Some(green_comet_at)),
            None,
        );
        let (red, green) = (path("red.fits"), path("green.fits"));
        let (red_comet, green_comet) = (path("red-comet.fits"), path("green-comet.fits"));
        let placed = RegisteredChannels::prepare_on::<crate::prepare::NoTools>(
            &[
                (StackColorRole::Red, red_comet.as_path()),
                (StackColorRole::Green, green_comet.as_path()),
            ],
            &[],
            Some(&red),
            &[Some(red.as_path()), Some(green.as_path())],
            None,
            None,
            &GpuOptions::cpu(),
        )
        .unwrap();
        for plane in &placed.planes {
            let (x, y) = peak(plane, placed.shape.width);
            assert!(
                x.abs_diff(200) <= 1 && y.abs_diff(150) <= 1,
                "the comet is at {x}, {y}"
            );
        }
        // The line the comet drew is not known: each path is where the
        // channel's stack made on the stars holds the comet, on the grid.
        for (placement, held) in placed
            .placements
            .iter()
            .zip([(200.0, 150.0), (213.0, 146.0)])
        {
            let comet = placement.comet.as_ref().expect("a placed comet");
            assert!(comet.measured);
            assert!(
                (comet.nucleus.0 - 200.0).abs() < 0.5 && (comet.nucleus.1 - 150.0).abs() < 0.5,
                "{comet:?}"
            );
            assert!(
                comet.path.iter().all(|point| {
                    (point.0 - held.0).abs() < 0.5 && (point.1 - held.1).abs() < 0.5
                }),
                "{comet:?}"
            );
        }

        // A comet stack with no coma in it cannot be placed.
        let sky = LinearImage::new(480, 360, 1, vec![0.05; 480 * 360]).unwrap();
        write(&path("empty.fits"), &sky, None);
        let empty = path("empty.fits");
        let error = RegisteredChannels::prepare_on::<crate::prepare::NoTools>(
            &[(StackColorRole::Red, empty.as_path())],
            &[],
            Some(&red),
            &[Some(red.as_path())],
            None,
            None,
            &GpuOptions::cpu(),
        )
        .err()
        .expect("no comet to place");
        assert!(
            format!("{error:#}").contains("no comet could be found"),
            "{error:#}"
        );
    }

    /// Green was taken an hour after red, with the mount 3 pixels across
    /// and 2 down from where it was for red, while the comet moved 10
    /// pixels across and 4 up an hour. Each comet stack is placed by its
    /// channel's star stack and moved back to red's moment, so both comets
    /// land on one place.
    #[test]
    fn a_comet_stack_is_placed_by_its_star_stack_at_the_first_comets_moment() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        let moment = 2_460_960.0;
        let motion = |julian_date: f64| crate::stacked_comet::CometMotion {
            pixels_per_hour: (10.0, -4.0),
            julian_date,
        };
        let red_comet_at = (200.0, 150.0);
        // In green's own pixels: an hour along, and where green's field
        // puts it.
        let green_comet_at = (200.0 + 10.0 + 3.0, 150.0 - 4.0 + 2.0);
        write(&path("red.fits"), &field((0.0, 0.0), None), None);
        write(&path("green.fits"), &field((3.0, 2.0), None), None);
        write(
            &path("red-comet.fits"),
            &field((0.0, 0.0), Some(red_comet_at)),
            Some(StackedComet::of(red_comet_at, []).moving(motion(moment))),
        );
        write(
            &path("green-comet.fits"),
            &field((3.0, 2.0), Some(green_comet_at)),
            Some(StackedComet::of(green_comet_at, []).moving(motion(moment + 1.0 / 24.0))),
        );
        let (red, green) = (path("red.fits"), path("green.fits"));
        let (red_comet, green_comet) = (path("red-comet.fits"), path("green-comet.fits"));
        let placed = RegisteredChannels::prepare_on::<crate::prepare::NoTools>(
            &[
                (StackColorRole::Red, red_comet.as_path()),
                (StackColorRole::Green, green_comet.as_path()),
            ],
            &[],
            Some(&red),
            &[Some(red.as_path()), Some(green.as_path())],
            None,
            None,
            &GpuOptions::cpu(),
        )
        .unwrap();
        for plane in &placed.planes {
            let (x, y) = peak(plane, placed.shape.width);
            assert!(
                x.abs_diff(200) <= 1 && y.abs_diff(150) <= 1,
                "the comet is at {x}, {y}"
            );
        }
        // The green comet was moved by its star stack's registration.
        let green_placement = placed.placements[1].registration.as_ref().unwrap();
        assert!(green_placement.matched_stars > 10, "{green_placement:?}");

        // Without twins, a comet stack is registered as any stack is.
        let error = RegisteredChannels::prepare_on::<crate::prepare::NoTools>(
            &[(StackColorRole::Green, green_comet.as_path())],
            &[],
            Some(&red),
            &[],
            None,
            None,
            &GpuOptions::cpu(),
        );
        assert!(error.is_err());
    }

    fn channels(width: usize, height: usize, planes: Vec<Vec<f32>>) -> RegisteredChannels {
        RegisteredChannels {
            shape: ImageShape {
                width,
                height,
                channels: planes.len(),
            },
            planes,
            names: Vec::new(),
            placements: Vec::new(),
            backgrounds: Vec::new(),
            tools: Vec::new(),
            continuum: Vec::new(),
            sums: Vec::new(),
            short_exposures: Vec::new(),
            empty_edges: Vec::new(),
            saturated: BTreeMap::new(),
            states: BTreeMap::new(),
            starless: BTreeMap::new(),
            strengths: BTreeMap::new(),
            fits: BTreeMap::new(),
        }
    }

    #[test]
    fn a_shifted_pass_comes_back_to_where_it_was() {
        let image = LinearImage::new(5, 4, 1, (0..20).map(|value| value as f32).collect()).unwrap();
        let moved = shift_mirrored(&image, [2, 2]).unwrap();
        assert_eq!((moved.width, moved.height), (7, 6));
        // The image sits 2 pixels down and right; the edges uncovered
        // mirror it.
        assert_eq!(moved.data[2 * 7 + 2], 0.0);
        assert_eq!(moved.data[2 * 7], 1.0);
        assert_eq!(moved.data[0], 6.0);
        assert_eq!(unshift(&moved, [2, 2], 5, 4).unwrap().data, image.data);
        // Shifted by different amounts across and down.
        let apart = shift_mirrored(&image, [3, 1]).unwrap();
        assert_eq!((apart.width, apart.height), (8, 5));
        assert_eq!(unshift(&apart, [3, 1], 5, 4).unwrap().data, image.data);
        let doubled =
            LinearImage::new(5, 4, 1, image.data.iter().map(|v| v * 3.0).collect()).unwrap();
        assert_eq!(average(&image, &doubled).unwrap().data[3], 6.0);
    }

    /// Seams 446 pixels apart across and 348 down, as BlurXTerminator left
    /// on the Cat's Eye, are found in the difference of two passes.
    #[test]
    fn the_seams_spacing_is_measured_from_two_passes() {
        let (width, height) = (2400, 1800);
        let seams = |offset: usize| -> LinearImage {
            let data = (0..width * height)
                .map(|at| {
                    let (x, y) = (at % width, at / width);
                    let smooth = (x as f32 / width as f32) * 0.3 + (y as f32 / height as f32) * 0.2;
                    let seam = |position: usize, spacing: usize| {
                        let phase = (position + offset) % spacing;
                        if phase < 3 {
                            0.002
                        } else {
                            0.0
                        }
                    };
                    smooth + seam(x, 446) + seam(y, 348)
                })
                .collect();
            LinearImage::new(width, height, 1, data).unwrap()
        };
        let [across, down] = seam_spacing(&seams(0), &seams(192));
        assert_eq!(across, Some(446));
        assert_eq!(down, Some(348));
        // Two passes alike have no seams to tell apart.
        assert_eq!(seam_spacing(&seams(0), &seams(0)), [None, None]);
    }

    #[test]
    fn a_track_is_kept_by_what_ran_on_it() {
        // What a chain started after a deconvolution, or after another
        // chain, is kept by.
        let image = LinearImage::new(1, 1, 1, vec![0.5]).unwrap();
        let mut track: Track<&str> = Track::new(image.clone(), "stack-1");
        track.deconvolution = Some("deconvolved".to_string());
        track.last = Some("deconvolved".to_string());
        assert_eq!(track.group_part(), "stack-1:deconvolved");
        track.chain = vec!["nxt"];
        track.last = Some("after-nxt".to_string());
        track.settle();
        assert_eq!(track.revision, "after-nxt");
        assert!(track.deconvolution.is_none() && track.chain.is_empty());
        assert_eq!(track.group_part(), "after-nxt:");
        track.replace(image, "background:1".to_string());
        assert_eq!(track.revision, "background:1");
    }

    #[test]
    fn a_region_is_the_channels_interleaved() {
        // Two 3 x 2 channels: one counts up, one counts up from 100.
        let first: Vec<f32> = (0..6).map(|v| v as f32).collect();
        let second: Vec<f32> = (0..6).map(|v| 100.0 + v as f32).collect();
        let image = channels(3, 2, vec![first, second]);
        let whole = image.read(image.shape().region()).unwrap();
        assert_eq!(
            whole,
            [0.0, 100.0, 1.0, 101.0, 2.0, 102.0, 3.0, 103.0, 4.0, 104.0, 5.0, 105.0]
        );
        let corner = image
            .read(Region {
                x: 1,
                y: 1,
                width: 2,
                height: 1,
            })
            .unwrap();
        assert_eq!(corner, [4.0, 104.0, 5.0, 105.0]);
    }

    #[test]
    fn a_region_outside_the_image_is_refused() {
        let image = channels(3, 2, vec![vec![0.0; 6]]);
        let outside = Region {
            x: 2,
            y: 0,
            width: 2,
            height: 1,
        };
        assert!(image.read(outside).is_err());
    }
}
