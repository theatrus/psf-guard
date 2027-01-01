//! The window's panes.
//!
//! - **Left: one tree** of the whole document (`tree.rs`), which reads
//!   bottom to top as a layer panel does: the final picture and the steps
//!   on it, the layers of the Combine stage, the masks, then each input
//!   with its steps and its stack. A row uses everything below it, and an
//!   edit that belongs to one input or one layer is indented under it.
//!   Setup is fixed at the foot of the tree.
//! - **Middle: the canvas**, split into one or more panes. A pane shows the
//!   result up to the selected row, unless it is pinned.
//! - **Right: the selected row's controls** (`inspector.rs`).
//!
//! What a row is, what a pane shows and how a split chooses its panes are
//! decided in `psf-studio-core`'s `studio/place.rs`, which knows of no toolkit. These files
//! only lay that out with GPUI, and turn a place into what the canvas draws.

use super::sliders::{layer_hue_at, mask_hue_at};
use super::{picture_patches, Drag, SliderId, Studio, Tool};
use crate::studio_model::InputName;
// The scene a document becomes, and the settings of the steps a person
// adds, are in `psf-studio-scene`. They keep their paths here.
use crate::image_steps::Accepts;
use crate::store_tiles::{BandState, BandStretch};
use crate::studio_model::{
    flow_operations, panes, ColorRange, LayerRecord, LayerSource, MaskRecord, Place, Row,
    SharedMask, Split, StageKind, StepKind, StepRecord, Stroke, StrokeMode,
};
use crate::{color_steps, detail_steps, multiscale_step, tone_curve_step, tone_step};
use gpui::{
    canvas, div, prelude::*, px, relative, rgb, AnyElement, Context, MouseButton, MouseDownEvent,
    Rgba, SharedString, Window,
};
pub(super) use psf_studio_scene::scene::*;
use seiza_compose::picture::Segment;
use seiza_stretch::StretchModel;
use std::sync::Arc;
use uuid::Uuid;

/// How many samplings of the combined picture are kept, so returning to a
/// row draws with its samples at once.
const PICTURE_SAMPLINGS_KEPT: usize = 4;

pub(super) const BACKGROUND: u32 = 0x16181c;
pub(super) const PANE: u32 = 0x1e2126;
/// The ground of a group of related controls in the inspector: darker
/// than the pane, so the controls on it stand out.
pub(super) const GROUP: u32 = 0x181a1f;
pub(super) const CONTROL: u32 = 0x2a2e34;
pub(super) const SELECTED: u32 = 0x3b6ea8;
pub(super) const TEXT: u32 = 0xd8dee6;
/// The edge of a tree row, by what the row is, so the parts of the flow
/// read apart at a glance: an input's linear steps, its steps after the
/// stretch, processing tools, adjustments, and groups. Muted, so they mark
/// the rows without drawing the eye from the picture.
pub(super) const KIND_LINEAR: u32 = 0x4f7396;
pub(super) const KIND_STRETCHED: u32 = 0xa07e45;
pub(super) const KIND_TOOL: u32 = 0x7d65a3;
pub(super) const KIND_ADJUSTMENT: u32 = 0x478c80;
pub(super) const KIND_GROUP: u32 = 0x6f7684;
pub(super) const QUIET: u32 = 0x8a93a0;
/// Pixel math as it is typed: a number, an input, the picture beneath a
/// step, a function, and a name or a character the expression cannot use.
pub(super) const MATH_NUMBER: u32 = 0xd9a85b;
pub(super) const MATH_INPUT: u32 = 0x6cc5b3;
pub(super) const MATH_BENEATH: u32 = 0x7fb2e5;
pub(super) const MATH_FUNCTION: u32 = 0xb99be0;
pub(super) const MATH_WRONG: u32 = 0xe07a6e;
/// Behind the context line while a mask is being edited.
const MASK_CONTEXT: u32 = 0x7a4a12;
/// The ground of a warning: something is not shown as the document has it.
pub(super) const WARNING: u32 = 0x7a4a12;
/// The ground of a pane's marker while the view stretch draws the pane:
/// what is shown is not what the document keeps.
pub(super) const VIEW_ONLY: u32 = 0x5b4b8a;

/// PSF Studio's mark, from the application icon.
pub(super) fn brand_mark() -> Arc<gpui::Image> {
    static MARK: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
    MARK.get_or_init(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../../../icons/128x128.png").to_vec(),
        ))
    })
    .clone()
}

/// The most characters a picture's name keeps, as PSF Guard's server does.
pub(super) const MAX_PICTURE_NAME: usize = 120;

/// The names documents had before they were named after their picture.
pub(super) const SETUP_NAMES: [&str; 2] = ["PSF Guard default color", "Default"];

impl Studio {
    /// The picture's name: the document's, or for a document named after
    /// the setup it started from, the name of its store.
    pub(super) fn picture_name(&self) -> String {
        let named = &self.document.name;
        if !SETUP_NAMES.contains(&named.as_str()) {
            return crate::studio_model::shown_name(named).to_string();
        }
        self.store_path()
            .and_then(|store| store.file_stem())
            .map_or_else(
                || "Untitled".to_string(),
                |stem| stem.to_string_lossy().into_owned(),
            )
    }
}

/// A layer's color for its swatch. A layer's color is scaled so the layers
/// sum to full scale; the swatch shows its hue at full brightness. The
/// color is in the working space, and the swatch is drawn in sRGB: a color
/// sRGB lacks loses saturation but keeps its hue.
pub(super) fn swatch(color: [f32; 3], alpha: f32) -> Rgba {
    let brightest = color.iter().copied().fold(f32::MIN_POSITIVE, f32::max);
    let [r, g, b] = crate::canvas::WORKING_SPACE.map_to_display(
        color.map(|part| part / brightest),
        seiza_compose::space::WorkingSpace::Srgb,
    );
    Rgba {
        r: r.clamp(0.0, 1.0),
        g: g.clamp(0.0, 1.0),
        b: b.clamp(0.0, 1.0),
        a: alpha,
    }
}

impl Studio {
    // ---- what the selection is ------------------------------------------

    /// The selected step: an input's, a layer's own, or a Finish step.
    /// The mask the range controls change: the selected step's (an
    /// adjustment layer's step's is its layer's), or the selected layer's.
    /// Changes the range of color the selected shared mask selects, and
    /// writes the mask's pixel math from the changed range. Does nothing
    /// for a mask that selects no range of color.
    pub(super) fn change_mask_color(&mut self, change: impl FnOnce(&mut ColorRange)) {
        let Row::Mask(id) = &self.selected else {
            return;
        };
        let id = *id;
        let Some(mut range) = self
            .document
            .mask(id)
            .and_then(|mask| mask.color_range().cloned())
        else {
            return;
        };
        change(&mut range);
        if let Err(problem) = self.document.set_mask_color(id, range) {
            self.say(&problem);
        }
    }

    pub(super) fn range_mask_mut(&mut self) -> Option<&mut Option<MaskRecord>> {
        if let Some(step) = self.selected_step() {
            return self.document.step_mask_mut(step);
        }
        match self.selected {
            Row::Layer(id) => self.document.layer_mut(id).map(|layer| &mut layer.mask),
            _ => None,
        }
    }

    /// The setting at `index` of the selected step's stretch of `kind`:
    /// its key, its label and its slider's range. The White point of a
    /// GHS, Linear or Asinh stretch that is its input's first reaches up
    /// to the input's brightest sample, so a curve can take in a bright
    /// head the range's white leaves out, such as a comet's.
    pub(super) fn stretch_setting(
        &self,
        kind: &str,
        index: usize,
    ) -> Option<(&'static str, &'static str, f64, f64)> {
        let (key, label, low, high) = *stretch_settings(kind).get(index)?;
        let reaches = key == "white" && matches!(kind, "ghs" | "linear" | "asinh");
        let high = if reaches {
            high.max(self.white_reach().unwrap_or(1.0))
        } else {
            high
        };
        Some((key, label, low, high))
    }

    /// The selected input's brightest sample in its stretch range, where
    /// the range's white is 1, when the selected step is the input's
    /// first stretch. A later stretch reads what the first left, from 0
    /// to 1.
    fn white_reach(&self) -> Option<f64> {
        let Row::InputStep { channel, step } = &self.selected else {
            return None;
        };
        if !self.document.is_first_stretch(*step) {
            return None;
        }
        let band = self.band_info.band_of(channel)?;
        let bands = Arc::as_ptr(&self.band_info) as usize;
        // The range the stretch reads: the input after its Linear steps.
        let states = psf_studio_scene::scene::stretched_states(&self.document, &self.band_info);
        if let Some((known_bands, known_band, known_states, reach)) = &*self.white_reach.borrow()
            && (*known_bands, *known_band) == (bands, band)
            && *known_states == states
        {
            return Some(f64::from(*reach));
        }
        let reach = self.band_info.brightest_in_range(band, &states)?;
        *self.white_reach.borrow_mut() = Some((bands, band, states, reach));
        Some(f64::from(reach))
    }

    pub(super) fn selected_step(&self) -> Option<Uuid> {
        match &self.selected {
            Row::InputStep { step, .. } | Row::LayerStep { step, .. } => Some(*step),
            // An adjustment layer's step.
            Row::Layer(layer) => self
                .layer(*layer)?
                .source
                .adjustment_step()
                .map(|step| step.id),
            _ => None,
        }
    }

    /// The stars the selected row is about: the stars of a selected input
    /// or one of its steps, the stars a selected layer shows, or the first
    /// stars a selected group of layers shows. `None` for any other row.
    pub(super) fn selected_stars(&self) -> Option<String> {
        let is_stars = |channel: &str| channel.is_stars();
        match &self.selected {
            Row::Input(channel)
            | Row::InputStack(channel)
            | Row::InputStep { channel, .. }
            | Row::InputGroup { first: channel, .. } => is_stars(channel).then(|| channel.clone()),
            Row::Layer(id) | Row::LayerStep { layer: id, .. } | Row::LayerMask(id) => {
                self.stars_shown_by(self.layer(*id)?)
            }
            Row::Mask(_) | Row::Combined | Row::Final => None,
        }
    }

    /// The stars `layer` shows, or the first stars a group's members show.
    pub(super) fn stars_shown_by(&self, layer: &LayerRecord) -> Option<String> {
        let of = |layer: &LayerRecord| match &layer.source {
            LayerSource::Band { band } if band.is_stars() => Some(band.clone()),
            _ => None,
        };
        match layer.source {
            LayerSource::Group => self.document.group_members(layer.id).find_map(of),
            _ => of(layer),
        }
    }

    /// The Star stretch step the selected row is about: the selected step
    /// when it is one, or else the one that stretches the selected stars.
    /// Its id, whether it is on, and its amount; `None` when there is none.
    pub(super) fn star_stretch(&self) -> Option<(Uuid, bool, f32)> {
        let selected = match &self.selected {
            Row::InputStep { step, .. } => self
                .document
                .step(*step)
                .map(|(_, step)| step)
                .filter(|step| step.kind.name() == flow_operations::STAR_STRETCH),
            _ => None,
        };
        selected
            .or_else(|| {
                crate::studio_model::star_stretch_step(&self.document, &self.selected_stars()?)
            })
            .map(|step| (step.id, step.enabled, amount(step).clamp(0.0, 8.0)))
    }

    /// Sets the Star stretch step's amount, from 0 to 8.
    fn set_star_stretch_amount(&mut self, step: Uuid, amount: f32) {
        let settings = self
            .document
            .step(step)
            .and_then(|(_, step)| match &step.kind {
                StepKind::Operation { settings, .. } => Some(with_amount(
                    flow_operations::STAR_STRETCH,
                    settings,
                    amount.clamp(0.0, 8.0),
                )),
                StepKind::Heal { .. } => None,
            });
        if let Some(settings) = settings {
            self.document.set_step_settings(step, settings);
        }
    }

    /// Sets one of the Star stretch step's settings, `key`, to `value`.
    pub(super) fn set_star_setting(
        &mut self,
        step: Uuid,
        key: &str,
        value: impl Into<serde_json::Value>,
    ) {
        let settings = self
            .document
            .step(step)
            .and_then(|(_, step)| match &step.kind {
                StepKind::Operation { settings, .. } => {
                    let mut settings = if settings.is_object() {
                        settings.clone()
                    } else {
                        serde_json::json!({})
                    };
                    settings[key] = value.into();
                    Some(settings)
                }
                StepKind::Heal { .. } => None,
            });
        if let Some(settings) = settings {
            self.document.set_step_settings(step, settings);
        }
    }

    /// Chooses how the selected stars are stretched: by a Star stretch,
    /// which they get when they have none, or without it, each input's
    /// stars as their input or with a stretch of their own. A new Star
    /// stretch is for the stars of the whole group, so each star keeps its
    /// color. The store keeps the stars differently for the two, so the
    /// tools need to run again after a change.
    pub(super) fn use_star_stretch(&mut self, on: bool) {
        match (self.star_stretch(), on) {
            (Some((id, enabled, _)), _) if enabled != on => {
                self.document.set_step_enabled(id, on);
            }
            (None, true) => {
                let Some(stars) = self.selected_stars() else {
                    return;
                };
                let band = crate::studio_model::nesting_group(&self.document, &stars)
                    .map_or(stars, |(band, _)| band);
                self.document.add_star_stretch(&band);
            }
            _ => return,
        }
        // The store keeps the stars as stacked for the Star stretch and
        // stretched without it, so the picture follows the choice once
        // the store is prepared again: the tools run on their own a
        // moment later, unless automatic runs are off.
        self.refresh_canvas();
    }

    /// The selected adjustment layer that changes the picture as a Finish
    /// step does, with its step.
    pub(super) fn selected_step_layer(&self) -> Option<(&LayerRecord, &StepRecord)> {
        let Row::Layer(id) = &self.selected else {
            return None;
        };
        let layer = self.layer(*id)?;
        let step = layer.source.adjustment_step()?;
        is_step_layer(step).then_some((layer, step))
    }

    pub(super) fn layer(&self, id: Uuid) -> Option<&LayerRecord> {
        self.document.layers().iter().find(|layer| layer.id == id)
    }

    /// The selected layer, or the layer whose mask is selected: edits made
    /// with a layer's mask selected are edits of the layer.
    fn selected_layer(&self) -> Option<&LayerRecord> {
        match &self.selected {
            Row::Layer(id) | Row::LayerMask(id) => self.layer(*id),
            _ => None,
        }
    }

    /// The selected shared mask.
    pub(super) fn selected_mask(&self) -> Option<&SharedMask> {
        match &self.selected {
            Row::Mask(id) => self.document.mask(*id),
            _ => None,
        }
    }

    /// Whether the selected input step takes a painted mask: a tool or a
    /// deconvolution, whose result preparing the picture mixes with the
    /// input it ran on through the mask.
    pub(super) fn input_step_masks(&self, id: Uuid) -> bool {
        self.document.step(id).is_some_and(|(stage, step)| {
            stage == StageKind::Linear
                && (crate::studio_model::is_tool_step(step)
                    || step.kind.name() == flow_operations::DECONVOLUTION)
        })
    }

    /// Whether the mask brush has something to paint: the canvas draws
    /// masks for layers, for a layer's own adjustments and for Finish
    /// steps, and touch-ups for shared masks. An input's tool or
    /// deconvolution takes a painted mask that preparing the picture
    /// applies.
    pub(super) fn can_mask(&self) -> bool {
        match &self.selected {
            Row::InputStep { step, .. } => self.input_step_masks(*step),
            // Behind a shared mask, painting limits the layer as well; the
            // shared mask is touched up on its own row.
            Row::Layer(id) | Row::LayerMask(id) => self.layer(*id).is_some(),
            Row::Mask(_) => true,
            Row::LayerStep { step, .. } => self
                .document
                .step(*step)
                .is_some_and(|(_, step)| matches!(step.kind, StepKind::Operation { .. })),
            _ => false,
        }
    }

    /// What the brush paints: the layer, the step, or the shared mask the
    /// selected row is.
    pub(super) fn mask_target(&self) -> Option<Uuid> {
        match &self.selected {
            Row::Layer(id) | Row::Mask(id) | Row::LayerMask(id) => Some(*id),
            Row::LayerStep { step, .. } => Some(*step),
            Row::InputStep { step, .. } if self.input_step_masks(*step) => Some(*step),
            _ => None,
        }
    }

    /// The blur of the selected row's painted mask, when it has one. A
    /// layer behind a shared mask has the blur of the strokes painted on
    /// the layer as well.
    pub(super) fn mask_blur(&self) -> Option<f32> {
        let painted = |record: &Option<MaskRecord>| match record {
            Some(MaskRecord::Painted(mask)) => Some(mask.blur),
            _ => None,
        };
        match &self.selected {
            Row::Layer(id) | Row::LayerMask(id) => {
                let layer = self.layer(*id)?;
                layer
                    .painted_too
                    .as_ref()
                    .map(|mask| mask.blur)
                    .or_else(|| painted(&layer.mask))
            }
            Row::LayerStep { step, .. } | Row::InputStep { step, .. } => {
                painted(&self.document.step(*step)?.1.mask)
            }
            _ => None,
        }
    }

    /// The blur the Blur slider shows: of the selected row's painted mask,
    /// or, with the mask brush in hand on a row that has none yet, the
    /// blur its first stroke will make the mask with. `None` where the
    /// brush paints no mask of the row's own: a shared mask's touch-ups
    /// are smoothed with the shared mask.
    pub(super) fn brush_blur(&self) -> Option<f32> {
        self.mask_blur().or_else(|| {
            (self.tool == Tool::Brush && self.can_mask() && !matches!(self.selected, Row::Mask(_)))
                .then_some(self.pending_mask_blur)
        })
    }

    /// Whether the brush's mask has a stroke that Undo stroke can remove.
    pub(super) fn can_undo_stroke(&self) -> bool {
        self.mask_target()
            .is_some_and(|target| self.document.stroke_count(target) > 0)
    }

    /// The part of the document the picture keeps, as left, top, right and
    /// bottom: the person's rectangle, the store's automatic crop, or all.
    ///
    /// For a rotated crop it is the largest upright rectangle of the
    /// document inside the turned frame, about the same centre. The
    /// picture's stretches, its histogram and its server preview are
    /// worked out from this rectangle, which holds only pixels the
    /// picture keeps. The canvas and an export use the turned frame
    /// itself, from [`Self::turned_crop`].
    pub(super) fn crop_rect(&self) -> Option<[f32; 4]> {
        let size = self.canvas.read(|shared| shared.canvas.document_size);
        psf_studio_scene::render::crop_rect(self.document.crop, self.band_info.crops(), size)
    }

    /// The strokes shown over the image while a brush is in hand: the
    /// selected row's mask. Its gradients are shown by their guides.
    fn selected_strokes(&self) -> Vec<Segment> {
        if let Some(layer) = self.selected_layer() {
            return stroke_segments(layer_strokes(layer));
        }
        if let Some(mask) = self.selected_mask() {
            return mask.touch_ups.iter().flat_map(segments).collect();
        }
        self.selected_step()
            .and_then(|id| self.document.step(id))
            .map(|(_, step)| stroke_segments(step_strokes(step)))
            .unwrap_or_default()
    }

    /// Whether the selected row has strokes to show: a painted mask, or a
    /// heal's stroke.
    pub(super) fn has_strokes(&self) -> bool {
        !self.selected_strokes().is_empty()
    }

    /// Selects a row of the tree. A pane that is not pinned follows.
    pub(super) fn select(&mut self, row: Row) {
        // A stack's facts are read from the picture's sources folder when
        // its row is selected, so they are the folder's as it is now.
        if matches!(row, Row::InputStack(_) | Row::Input(_)) {
            self.read_stack_facts();
        }
        // Pixel math being typed for another row is not applied: it ends
        // as Esc ends it.
        if self.selected != row {
            self.mask_math = None;
            self.confirm_remove = None;
        }
        self.selected = row;
        // A slider value being typed for the row selected before is not
        // applied to this one.
        self.drop_stale_slider_input();
        // Any row of the tree shows the canvas again.
        self.setup_open = false;
        if self.tool == Tool::Brush && !self.can_mask() {
            self.tool = Tool::Pan;
        }
        self.refresh_canvas();
    }

    /// The pixel math being edited, while its editor has the keyboard
    /// focus.
    fn math_edit_in_focus(&mut self, window: &Window) -> Option<&mut super::math_editor::MathEdit> {
        let focused = self
            .mask_math_focus
            .as_ref()
            .is_some_and(|focus| focus.is_focused(window));
        self.mask_math.as_mut().filter(|_| focused)
    }

    /// Divides the canvas another way. No pane stays pinned.
    pub(super) fn set_split(&mut self, split: Split) {
        self.split = split;
        self.drag = None;
        self.pins.clear();
        self.refresh_canvas();
        // The panes changed size, so the document is fitted to one again.
        self.canvas.edit(|canvas| canvas.fit());
    }

    // ---- the canvas -----------------------------------------------------

    /// The view stretch, as the stretches of a channel nothing stretches
    /// yet. Seiza's automatic midtones stretch if its settings do not read.
    pub(super) fn view_stretch_stages(&self) -> Vec<StretchModel> {
        vec![serde_json::from_value(self.view_stretch.clone())
            .unwrap_or(StretchModel::AutoMtf(Default::default()))]
    }

    /// Moves an HDR picture's headroom by `stops`, within the headroom's
    /// range.
    pub(super) fn step_headroom(&mut self, stops: f32) {
        if let Some(headroom) = self.document.headroom {
            let (_, _, low, high) = tone_step::HEADROOM;
            let headroom = (headroom + stops).clamp(low, high);
            self.document.headroom = Some(headroom);
            self.last_headroom = headroom;
        }
    }

    /// Makes the whole picture HDR, at the headroom it had or two stops, or
    /// SDR.
    pub(super) fn set_hdr(&mut self, on: bool) {
        self.last_headroom = self.document.headroom.unwrap_or(self.last_headroom);
        self.document.headroom = on.then_some(self.last_headroom);
        // An SDR picture has nothing above white to mark.
        if !on {
            self.canvas.edit(|canvas| canvas.show_hdr_range = false);
        }
        // A canvas that cannot show brighter than white would show no
        // change, so say why.
        if let Some(warning) = self.hdr_warning() {
            self.say(&format!("HDR is on. {warning}"));
        }
    }

    /// How much the selected Finish step's mask covers each of the
    /// picture's `samples` samples, patch after patch, as the sampling read
    /// them. `None` when the selected row is not a Finish step with a mask,
    /// or the samples are not of the current patches.
    fn masked_area(&self, samples: usize) -> Option<Vec<f32>> {
        // Samples of an earlier sampling stand in while new ones are read;
        // they may be of another crop, so their patches are not these.
        if self.picture_samples.as_ref().map(|(id, _)| *id) != self.picture_wanted {
            return None;
        }
        let strokes = match (&self.selected, self.selected_step_layer()) {
            (_, Some((layer, step))) => match step.kind {
                StepKind::Heal { .. } => step_strokes(step),
                StepKind::Operation { .. } => layer_strokes(layer),
            },
            _ => return None,
        };
        if strokes.is_empty() {
            return None;
        }
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        let rect = self
            .crop_rect()
            .unwrap_or([0.0, 0.0, width as f32, height as f32]);
        let (patches, size) = picture_patches(rect);
        let size = size as usize;
        let covers: Vec<f32> = patches
            .iter()
            .flat_map(|origin| {
                seiza_compose::render::paint_mask(
                    &strokes,
                    seiza_compose::ReferenceRegion {
                        x: origin[0] as usize,
                        y: origin[1] as usize,
                        width: size,
                        height: size,
                    },
                )
            })
            .collect();
        (covers.len() == samples).then_some(covers)
    }

    /// The place the histogram counts: what the selected row's pane shows,
    /// whatever the panes are pinned to. `None` for a mask, which has no
    /// picture to count.
    pub(super) fn histogram_place(&self) -> Option<Place> {
        let place = self.selected_place();
        (!matches!(place, Place::Mask(_) | Place::LayerMask(_))).then_some(place)
    }

    /// The histogram of the samples of the selected row's place, once the
    /// GPU has read the ones the picture now asks for. Until then the last
    /// one stays.
    pub(super) fn update_histogram(&mut self) {
        let Some((id, samples)) = self.final_samples.clone() else {
            return;
        };
        if self.final_wanted != Some(id) {
            return;
        }
        // A Finish step with a mask shows the histogram of its area: the
        // samples its strokes cover at least half.
        let covers = self.masked_area(samples.len() / 3);
        let pixels = samples.as_chunks::<3>().0;
        let chosen: Vec<f32> = match &covers {
            Some(covers) => pixels
                .iter()
                .zip(covers)
                .filter(|(_, cover)| **cover >= 0.5)
                .flat_map(|(pixel, _)| *pixel)
                .collect(),
            None => samples.to_vec(),
        };
        let mut histogram = crate::histogram::Histogram::of(&chosen, 1, self.final_peak);
        histogram.masked = covers.is_some();
        // A canvas of 16-bit samples leaves a comb in the counts, which
        // is smoothed away; 32-bit samples are counted as they are.
        if !self.canvas_is_float() {
            histogram.smooth();
        }
        // One input, or one input's layer on its own, is a gray picture.
        histogram.gray = self.sampled_place().is_some_and(|place| {
            place.is_input() || crate::studio_model::plan(&self.document, &place.view()).gray
        });
        // The sky is the whole picture's, whatever the mask's area is.
        let side = (pixels.len() / PICTURE_PATCHES).isqrt();
        self.picture_sky = (!histogram.gray)
            .then(|| psf_studio_core::signal_noise::patch_sky(&samples, side))
            .flatten();
        self.histogram = Some(Arc::new(histogram));
        self.finish_measuring(&samples, side);
    }

    pub(super) fn follow_picture(&mut self) {
        self.stop_measuring_unsampled();
        let sampled = self.canvas.read(|shared| shared.final_picture.clone());
        if let Some((id, samples)) = sampled
            && self
                .final_samples
                .as_ref()
                .is_none_or(|(known, _)| *known != id)
        {
            self.final_samples = Some((id, samples));
            self.update_histogram();
        }
        let Some(samples) = self.canvas.read(|shared| shared.picture.clone()) else {
            return;
        };
        let id = samples.request.id;
        // The canvas keeps its last sampling after the scenes stop asking
        // for one, as when a mask is shown. Taken in then, it would be
        // dropped again by the scenes it had built, at every tick.
        if self.picture_wanted != Some(id) {
            return;
        }
        let report = if self.picture_wanted == Some(id)
            && samples.request.source_generation == self.source_generation
        {
            self.parity_report.take()
        } else {
            None
        };
        if let Some(report) = &report {
            self.write_parity_report(report.clone(), samples.clone());
        }
        if self
            .picture_samples
            .as_ref()
            .is_some_and(|(known, _)| *known == id)
            && report.is_none()
        {
            return;
        }
        self.picture_samples = Some((id, samples.values.clone()));
        self.picture_kept.retain(|(known, _)| *known != id);
        self.picture_kept.insert(0, (id, samples.values.clone()));
        self.picture_kept.truncate(PICTURE_SAMPLINGS_KEPT);
        self.refresh_canvas();
    }

    /// Each band's stretch analysis at these background strengths. An
    /// analysis is kept, so a pane that returns to a place does not wait.
    pub(super) fn analysis(&mut self, states: &[BandState]) -> Arc<Vec<BandStretch>> {
        if let Some((_, known)) = self.analysed.iter().find(|(at, _)| at == states) {
            return known.clone();
        }
        let stretches = Arc::new(self.band_info.stretches(states).unwrap_or_default());
        self.analysed
            .insert(0, (states.to_vec(), stretches.clone()));
        self.analysed.truncate(8);
        stretches
    }

    /// Gives the input `channel` a Deconvolution step, before its tools and
    /// the background extraction, so it runs on the stack as it came, and
    /// selects it.
    pub(super) fn add_deconvolution(&mut self, channel: &str) {
        let step = StepRecord::new(StepKind::Operation {
            operation: flow_operations::DECONVOLUTION.to_string(),
            accepts: Accepts::Linear,
            settings: new_deconvolution(),
        });
        self.add_step_to(
            crate::studio_model::StepTarget::Input(channel.to_string()),
            step,
            crate::studio_model::InHand::input(channel),
        );
    }

    /// What a pane shows for the selected row: the row's own place, or,
    /// for a step that changes nothing in a pane of its input alone, a
    /// place where its change shows. The Star stretch step shows the stars
    /// of its input alone, and the Narrowband step the combined picture,
    /// where its balance is drawn.
    pub(super) fn selected_place(&self) -> Place {
        let place = self.selected.place(self.alone);
        let Row::InputStep { channel, step } = &self.selected else {
            return place;
        };
        let Some((_, record)) = self.document.step(*step) else {
            return place;
        };
        let name = record.kind.name();
        if name == flow_operations::NARROWBAND {
            return Place::Combined;
        }
        if name != flow_operations::STAR_STRETCH {
            return place;
        }
        // The stars the step is listed under, or else the first of the
        // stars it stretches that the store has.
        let stars = std::iter::once(channel.clone())
            .chain(crate::studio_model::star_stretch_members(record))
            .find(|stars| self.band_info.band_of(stars).is_some());
        match stars {
            Some(channel) => Place::Input {
                channel,
                after: Some(*step),
            },
            None => place,
        }
    }

    /// Sends the canvas what the document now asks it to draw: one scene
    /// per pane.
    pub(super) fn refresh_canvas(&mut self) {
        let started = std::time::Instant::now();
        // A crop being set starts, or is committed, with the tool in hand,
        // before the edit is recorded and the scenes are built.
        self.follow_crop_tool();
        self.follow_output_space();
        self.follow_screen_colors();
        self.note_edit();
        self.scene_version += 1;
        let selected = self.selected_place();
        let mut places = panes(self.split, &selected, &self.document);
        // While a mask is edited a person may watch the final picture in
        // place of the mask, to judge a change by its result.
        if self.mask_shows_picture && self.split == Split::One {
            for place in &mut places {
                if matches!(place, Place::Mask(_) | Place::LayerMask(_)) {
                    *place = Place::Final;
                }
            }
        }
        self.pins.resize(places.len(), None);
        for (place, pin) in places.iter_mut().zip(&self.pins) {
            if let Some(pinned) = pin {
                *place = pinned.clone();
            }
        }
        // The scenes are built off this thread; samples of an earlier
        // picture stand in until the new ones are read, so an output
        // stretch keeps its place while the picture changes.
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        self.scene_worker.submit(super::scene_worker::SceneJob {
            document: self.document.clone(),
            band_info: self.band_info.clone(),
            bands_generation: self.bands_generation,
            places: places.clone(),
            second_places: self.second_places(),
            view_stretch: self.view_stretch_stages(),
            picture_samples: self.picture_samples.clone(),
            kept_samples: self.picture_kept.clone(),
            scene_version: self.scene_version,
            histogram_place: self.sampled_place(),
            parity_wanted: self.parity_report.is_some() && self.band_info.store.is_some(),
            source_generation: self.source_generation,
            crop: self.crop_rect(),
            document_size: (width, height),
            store: self.store_path().map(std::path::Path::to_path_buf),
            planes: self.derived.clone(),
        });
        self.places = places;
        // The selected row's mask shows over the image while a person has
        // it switched on, so they see what they have painted.
        let mut overlay = if self.mask_shown {
            self.selected_strokes()
        } else {
            Vec::new()
        };
        // The selected row's gradients show by their guides while the
        // mask's overlay is on, or the Gradient tool is in hand.
        if self.mask_shown || self.tool == Tool::Gradient {
            let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
            overlay.extend(self.gradient_outlines((1.5 * self.scale_factor as f64 / zoom) as f32));
        }
        // A selected background extraction's protected regions show as
        // outlines.
        if self.selected_background_step().is_some() {
            let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
            overlay.extend(self.protected_outlines((1.5 * self.scale_factor as f64 / zoom) as f32));
        }
        // Where a heal copies from: the source an Option-click set, as a
        // cross, and the selected heal's source area at half strength.
        let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
        let line = (1.5 * self.scale_factor as f64 / zoom) as f32;
        if self.tool == Tool::Heal
            && let Some(source) = self.heal_source
        {
            overlay.extend(super::heal::source_cross(source, self.brush_radius(), line));
        }
        if let Some((_, step)) = self.selected_step().and_then(|id| self.document.step(id))
            && let StepKind::Heal { offset, .. } = &step.kind
        {
            overlay.extend(
                stroke_segments(step_strokes(step))
                    .into_iter()
                    .map(|segment| Segment {
                        from: [
                            segment.from[0] + offset[0] as f32,
                            segment.from[1] + offset[1] as f32,
                        ],
                        to: [
                            segment.to[0] + offset[0] as f32,
                            segment.to[1] + offset[1] as f32,
                        ],
                        value: 0.5,
                        ..segment
                    }),
            );
        }
        let wipe = (self.split == Split::Wipe).then_some(self.wipe);
        let (crop, turn, crop_marks) = self.crop_shown();
        let fit = std::mem::take(&mut self.crop_fit_wanted);
        // The brush's outline at the pointer is drawn over these; a pointer
        // move draws it again without building the scenes.
        self.overlay_base = overlay;
        let overlay = self.overlay_with_brush();
        self.canvas.edit(|canvas| {
            canvas.strokes = overlay;
            canvas.strokes_replaced += 1;
            canvas.wipe = wipe;
            canvas.show_crop(crop, turn, crop_marks);
            // A crop that starts or ends changes what a fit shows.
            if fit {
                canvas.fit();
            }
        });
        if super::timing() {
            eprintln!(
                "refresh: {:.1} ms on the UI thread",
                started.elapsed().as_secs_f64() * 1e3
            );
        }
    }

    /// Takes in what the scene worker built: which samplings the scenes
    /// ask for, and the histogram once its samples are read.
    pub(super) fn follow_scenes(&mut self) {
        // Samples of what is beneath a stretch, or a balance, came in: the
        // scenes are built again with them.
        if self.scene_worker.take_beneath_fresh() {
            self.refresh_canvas();
        }
        // A sampling or a heal's measure builds its scene from what the
        // worker resolved.
        let resolved = self.scene_worker.resolved();
        self.resolved_chains.beneath = resolved.beneath;
        self.resolved_chains.balance = resolved.balance;
        self.resolved_chains.exact = resolved.exact;
        let Some(outcome) = self.scene_worker.take_outcome() else {
            return;
        };
        if let Some(planes) = outcome.planes {
            self.scene_planes = planes;
        }
        if outcome.picture_wanted.is_none() {
            self.picture_samples = None;
        }
        self.picture_wanted = outcome.picture_wanted;
        // A sampling read before, as when a row is selected again, is the
        // one the scenes were built with: it is not read again.
        if let Some(id) = outcome.picture_wanted
            && self.picture_samples.as_ref().map(|(known, _)| *known) != Some(id)
            && let Some(kept) = self.picture_kept.iter().find(|(known, _)| *known == id)
        {
            self.picture_samples = Some(kept.clone());
        }
        if outcome.final_wanted.is_none() {
            self.histogram = None;
        }
        self.final_wanted = outcome.final_wanted;
        self.final_version = outcome.scene_version;
        self.final_peak = outcome.final_peak;
        self.update_histogram();
        self.stop_measuring_unsampled();
    }

    /// Ends a brush stroke. A mask stroke joins the selected row's mask. A
    /// heal stroke becomes a step where the selection is: of the selected
    /// input, of the selected layer, or of the combined picture.
    pub(super) fn commit_stroke(&mut self, stroke: Stroke) {
        match self.tool {
            Tool::Pan | Tool::Crop | Tool::Protect | Tool::Gradient | Tool::Highlight => {}
            Tool::Brush => {
                // The brush adds to a mask, or erases from it, as the
                // person chose.
                let mode = if self.brush_removes {
                    StrokeMode::Subtract
                } else {
                    StrokeMode::Add
                };
                let stroke = Stroke { mode, ..stroke };
                // A stroke the document refuses is explained beside the
                // brush's own line, until the next stroke.
                self.stroke_refused = self
                    .paint_mask_stroke(stroke)
                    .err()
                    .map(|error| format!("Not painted: {error}."));
            }
            Tool::Heal => {
                // Copy from where a person set, or from the source Seiza
                // chooses for the stroke.
                let (wanted, matched) = (self.heal_offset, self.heal_matches);
                if let Some(row) = self.add_heal(stroke, wanted, matched) {
                    self.selected = row;
                }
            }
        }
        self.refresh_canvas();
    }

    /// Adds a heal of `stroke` where the selection is: to the selected
    /// input, to the selected layer, above the selected adjustment, or on
    /// top of the picture. It copies from `wanted` away, kept inside the
    /// picture, or from the source Seiza chooses for the stroke. With
    /// `matched`, its copy is matched to the place healed along the stroke,
    /// measured on the picture the heal reads before it is added: the heal
    /// copies its source as it is until the match is measured. Returns
    /// the row it added, or `None` when the selection has nothing to heal.
    pub(super) fn add_heal(
        &mut self,
        stroke: Stroke,
        wanted: Option<[i64; 2]>,
        matched: bool,
    ) -> Option<Row> {
        let place = self.heal_reads();
        let offset = self.heal_source_for(place.as_ref(), &stroke, wanted);
        // The match is measured on a thread of its own, and the heal takes
        // it when it is measured.
        let step = StepRecord::new(StepKind::Heal {
            stroke: stroke.clone(),
            offset,
            shift: Vec::new(),
            matched: None,
        });
        let id = step.id;
        let row = self.add_heal_step(step);
        if matched && row.is_some() {
            self.start_heal_match(place.as_ref(), id, &stroke, offset);
        }
        row
    }

    /// Puts the heal `step` where the selection is, and returns the row it
    /// added, or `None` when the selection has nothing to heal.
    fn add_heal_step(&mut self, step: StepRecord) -> Option<Row> {
        let id = step.id;
        match self.selected.clone() {
            Row::Input(channel)
            | Row::InputStack(channel)
            | Row::InputStep { channel, .. }
            | Row::InputGroup { first: channel, .. } => self
                .document
                .insert_step(StageKind::Linear, usize::MAX, step.for_band(&channel))
                .ok()
                .map(|()| Row::InputStep { channel, step: id }),
            Row::Layer(layer) | Row::LayerStep { layer, .. } | Row::LayerMask(layer) => {
                let shows_pixels = self
                    .layer(layer)
                    .is_some_and(|layer| layer.source.shows_pixels());
                if shows_pixels {
                    self.document
                        .insert_layer_step(layer, step)
                        .is_ok()
                        .then_some(Row::LayerStep { layer, step: id })
                } else {
                    // An adjustment, such as a star removal, has no pixels
                    // of its own: the heal is a layer right above it, on the
                    // picture as it leaves it.
                    self.heal_above(layer, step).map(Row::Layer)
                }
            }
            Row::Combined | Row::Final | Row::Mask(_) => {
                Some(Row::Layer(self.document.add_picture_step(step)))
            }
        }
    }

    /// Puts a heal layer right above `layer`, in its group, and returns the
    /// heal layer's id. A group's heal is its top member, on what its
    /// members make. `None` when `layer` is gone.
    fn heal_above(&mut self, layer: Uuid, step: StepRecord) -> Option<Uuid> {
        let layers = self.document.layers();
        let at = layers.iter().position(|other| other.id == layer)?;
        let mut heal = crate::studio_model::adjustment_layer(step);
        let at = if layers[at].source == LayerSource::Group {
            // A group's members are directly beneath it.
            heal.group = Some(layer);
            at
        } else {
            heal.group = layers[at].group;
            at + 1
        };
        let id = heal.id;
        self.document.insert_layer(at, heal).ok()?;
        Some(id)
    }

    /// Applies a slider's new position, from 0 to 1, to the selected row.
    pub(super) fn slider_moved(&mut self, slider: SliderId, position: f32) {
        match slider {
            SliderId::VideoStop(index) => self.video_slider_moved(index, position),
            SliderId::VideoKey(index) => self.key_slider_moved(index, position),
            SliderId::ToolParam(index) => self.tool_slider_moved(index, position),
            SliderId::DeconvolutionParam(index) => {
                let Some(id) = self.selected_step() else {
                    return;
                };
                let Some((_, step)) = self.document.step(id) else {
                    return;
                };
                let StepKind::Operation { settings, .. } = &step.kind else {
                    return;
                };
                let Some((key, _, low, high)) = DECONVOLUTION_SETTINGS.get(index) else {
                    return;
                };
                // Every setting written out: Seiza refuses a step that
                // leaves one out.
                let mut settings =
                    crate::studio_model::filled_settings(flow_operations::DECONVOLUTION, settings);
                let value = low + (high - low) * f64::from(position);
                // The number of passes is whole.
                settings[*key] = if *key == "iterations" {
                    (value.round() as u64).into()
                } else {
                    value.into()
                };
                self.document.set_step_settings(id, settings);
            }
            SliderId::LineSumWeight(index) => {
                let Some(id) = self.selected_step() else {
                    return;
                };
                let Some((_, step)) = self.document.step(id) else {
                    return;
                };
                let StepKind::Operation { settings, .. } = &step.kind else {
                    return;
                };
                let Some((line, _)) = psf_studio_core::line_sum::inputs().nth(index) else {
                    return;
                };
                // Every setting written out, so the step holds the weights
                // it runs with. Hundredths, as the slider shows them.
                let mut settings =
                    crate::studio_model::filled_settings(flow_operations::LINE_SUM, settings);
                settings[line] = ((f64::from(position) * 100.0).round() / 100.0).into();
                self.document.set_step_settings(id, settings);
            }
            SliderId::BackgroundParam(index) => self.background_slider_moved(index, position),
            // Only the eyedropper sets a curve point; it has no slider.
            SliderId::CurvePoint => {}
            SliderId::ViewStretchParam(index) => {
                let kind = self.view_stretch["type"].as_str().unwrap_or_default();
                let Some((key, _, low, high)) = stretch_settings(kind).get(index) else {
                    return;
                };
                self.view_stretch[*key] = (low + (high - low) * f64::from(position)).into();
                keep_stretch_valid(&mut self.view_stretch, key);
            }
            SliderId::Headroom => {
                let (_, _, low, high) = tone_step::HEADROOM;
                self.document.headroom = Some(low + (high - low) * position);
            }
            SliderId::HdrKnee => {
                let (_, _, low, high) = tone_step::HDR_KNEE;
                self.document.hdr_knee = Some(low + (high - low) * position);
            }
            SliderId::RollOffKnee => {
                let (_, _, low, high) = tone_step::ROLL_OFF_KNEE;
                self.document
                    .set_roll_off(Some(low + (high - low) * position));
            }
            SliderId::CoreAmount | SliderId::CoreThreshold | SliderId::CoreScale => {
                let Some(id) = self.selected_step() else {
                    return;
                };
                let Some((
                    _,
                    StepRecord {
                        kind: StepKind::Operation { settings, .. },
                        ..
                    },
                )) = self.document.step(id)
                else {
                    return;
                };
                let mut settings = settings.clone();
                // The compression the sliders show, so moving one leaves
                // the others where they are.
                let mut core = crate::studio_model::core_compression(&settings);
                let position = f64::from(position);
                match slider {
                    SliderId::CoreAmount => core.amount = (position * 100.0).round() / 100.0,
                    // From 5 to 1000 sigmas, evenly in their log.
                    SliderId::CoreThreshold => {
                        core.threshold = (CORE_THRESHOLD.0
                            * (CORE_THRESHOLD.1 / CORE_THRESHOLD.0).powf(position))
                        .round();
                    }
                    // From 1 to 256 pixels, evenly in their log.
                    _ => core.scale = 256f64.powf(position).round().clamp(1.0, 256.0),
                }
                settings[CORE_COMPRESSION] = serde_json::to_value(core).unwrap_or_default();
                self.document.set_step_settings(id, settings);
            }
            SliderId::SkyFloor => {
                let Some(id) = self.selected_step() else {
                    return;
                };
                let Some((
                    _,
                    StepRecord {
                        kind: StepKind::Operation { settings, .. },
                        ..
                    },
                )) = self.document.step(id)
                else {
                    return;
                };
                let mut settings = settings.clone();
                // Two decimals, as the layered stretches' own.
                let floor = (MAX_SKY_FLOOR * f64::from(position) * 100.0).round() / 100.0;
                settings[SKY_FLOOR] = floor.into();
                self.document.set_step_settings(id, settings);
            }
            SliderId::FinishParam(index) => {
                let Some(id) = self.selected_step() else {
                    return;
                };
                let Some((_, step)) = self.document.step(id) else {
                    return;
                };
                let StepKind::Operation {
                    operation,
                    settings,
                    ..
                } = &step.kind
                else {
                    return;
                };
                let mut settings = settings.clone();
                if operation == tone_curve_step::OPERATION {
                    let curve = tone_curve_step::from_settings(&settings);
                    settings = tone_curve_step::to_settings(&tone_curve_step::with_slider(
                        &curve, index, position,
                    ));
                } else if color_steps::is_color_step(operation) {
                    let Some(control) = color_steps::controls(operation).into_iter().nth(index)
                    else {
                        return;
                    };
                    if !settings.is_object() {
                        settings = color_steps::new_settings(operation);
                    }
                    settings[control.key.as_str()] = control.at(position).into();
                } else if multiscale_step::is_multiscale(operation) {
                    let Some(control) = multiscale_step::controls(operation).into_iter().nth(index)
                    else {
                        return;
                    };
                    if !settings.is_object() {
                        settings = multiscale_step::new_settings(operation);
                    }
                    settings[control.key] = control.at(position).into();
                } else if detail_steps::is_detail_step(operation) {
                    let Some(control) = detail_steps::controls(operation).into_iter().nth(index)
                    else {
                        return;
                    };
                    if !settings.is_object() {
                        settings = detail_steps::new_settings(operation);
                    }
                    settings[control.key] = control.at(position).into();
                } else {
                    let Some((key, _, low, high)) = tone_step::control(index) else {
                        return;
                    };
                    if !settings.is_object() {
                        settings = tone_step::new_settings();
                    }
                    let value = f64::from(low + (high - low) * position);
                    settings[key] = if crate::studio_model::TONE_SCALES.contains(&key) {
                        value.round().into()
                    } else {
                        value.into()
                    };
                }
                self.document.set_step_settings(id, settings);
            }
            SliderId::BalanceParam(index) => {
                let Some(id) = self.selected_step() else {
                    return;
                };
                let Some((_, step)) = self.document.step(id) else {
                    return;
                };
                let StepKind::Operation { settings, .. } = &step.kind else {
                    return;
                };
                let Some((key, _, low, high)) = BALANCE_CONTROLS.get(index) else {
                    return;
                };
                let mut settings = settings.clone();
                if !settings["balance"].is_object() {
                    return;
                }
                // The step holds every balance setting once one is set.
                settings =
                    crate::studio_model::filled_settings(flow_operations::NARROWBAND, &settings);
                let value = low + (high - low) * f64::from(position);
                settings["balance"][*key] = ((value * 100.0).round() / 100.0).into();
                self.document.set_step_settings(id, settings);
            }
            SliderId::StretchParam(index) => {
                let Some(id) = self.selected_step() else {
                    return;
                };
                let Some((_, step)) = self.document.step(id) else {
                    return;
                };
                let StepKind::Operation { settings, .. } = &step.kind else {
                    return;
                };
                let kind = settings["model"]["type"].as_str().unwrap_or_default();
                let Some((key, _, low, high)) = self.stretch_setting(kind, index) else {
                    return;
                };
                let mut settings = settings.clone();
                settings["model"][key] = (low + (high - low) * f64::from(position)).into();
                keep_stretch_valid(&mut settings["model"], key);
                self.document.set_step_settings(id, settings);
            }
            SliderId::Amount => {
                let Some(id) = self.selected_step() else {
                    return;
                };
                let Some((
                    _,
                    StepRecord {
                        kind:
                            StepKind::Operation {
                                operation,
                                settings,
                                ..
                            },
                        ..
                    },
                )) = self.document.step(id)
                else {
                    return;
                };
                let amount = amount_range(operation)
                    .map_or(position, |(low, high)| low + (high - low) * position);
                let changed = with_amount(operation, settings, amount);
                self.document.set_step_settings(id, changed);
            }
            SliderId::LayerAmount => {
                let Some(layer) = self.selected_layer() else {
                    return;
                };
                let Some(StepRecord {
                    id,
                    kind:
                        StepKind::Operation {
                            operation,
                            settings,
                            ..
                        },
                    ..
                }) = layer.source.adjustment_step()
                else {
                    return;
                };
                let id = *id;
                let Some((low, high)) = amount_range(operation) else {
                    return;
                };
                let changed = with_amount(operation, settings, low + (high - low) * position);
                self.document.set_step_settings(id, changed);
            }
            SliderId::RangeLow | SliderId::RangeHigh | SliderId::RangeFeather => {
                // From and To run to the picture's peak, above white in
                // an HDR picture.
                let peak = self.document.peak();
                if let Some(Some(MaskRecord::Range { low, high, feather })) = self.range_mask_mut()
                {
                    match slider {
                        SliderId::RangeLow => *low = position * peak,
                        SliderId::RangeHigh => {
                            *high = if position >= RANGE_TOP_POSITION {
                                RANGE_BRIGHTEST
                            } else {
                                position * peak
                            };
                        }
                        _ => *feather = position * RANGE_MAX_FEATHER,
                    }
                }
            }
            SliderId::Reach => {
                // The slider covers reaches from a quarter to four, evenly
                // in powers of two.
                if let Row::Mask(id) = &self.selected
                    && let Some(mask) = self.document.mask_mut(*id)
                {
                    mask.reach = 2f32.powf(position * 4.0 - 2.0);
                }
            }
            SliderId::BrushSize => {
                // From a fine brush to a broad one, in points on screen.
                self.brush_size = super::brush::size_at(position);
            }
            SliderId::BrushFeather => {
                self.brush_feather = position.clamp(0.0, 1.0);
            }
            SliderId::SignalMap => {
                self.signal.strength = position;
                self.refresh_signal();
            }
            SliderId::BrushOpacity => {
                // Down to 1%: at none, a stroke would paint nothing.
                self.brush_opacity = position.clamp(0.01, 1.0);
            }
            SliderId::SaturationLevel => {
                let range = self.slider_ranges.borrow().get(&slider).copied();
                if let (Some(channel), Some(range)) = (self.selected.input(), range) {
                    let channel = channel.to_string();
                    let level = range.low + (range.high - range.low) * f64::from(position);
                    self.set_saturation(&channel, Some(level));
                }
            }
            SliderId::ContinuumColor(setting) => {
                let range = self.slider_ranges.borrow().get(&slider).copied();
                if let (Some(range), Some(mut color)) = (range, self.continuum_color()) {
                    let value = range.low + (range.high - range.low) * f64::from(position);
                    setting.set(&mut color, value);
                    self.set_continuum_color(Some(color));
                }
            }
            SliderId::CropAngle => {
                // From 45 degrees one way to 45 the other.
                self.set_crop_fine_angle(f64::from(position) * 90.0 - 45.0);
            }
            SliderId::CropRatioWidth => {
                self.set_crop_custom(0, Self::crop_custom_at(position));
            }
            SliderId::CropRatioHeight => {
                self.set_crop_custom(1, Self::crop_custom_at(position));
            }
            SliderId::GradientFeather(index) => self.set_gradient_feather(index, position),
            SliderId::GradientStrength(index) => self.set_gradient_strength(index, position),
            SliderId::NewGradientStrength => {
                self.gradient_strength = super::gradient::strength_at(position);
            }
            SliderId::MaskBlur => {
                // From none to 64 document pixels. A row with no painted
                // mask yet keeps the blur for its first stroke.
                let blur = super::brush::blur_at(position);
                let set = self
                    .mask_target()
                    .is_some_and(|id| self.document.set_mask_blur(id, blur));
                if !set {
                    self.pending_mask_blur = blur;
                }
            }
            SliderId::Smoothing => {
                // The slider covers blurs from none to 32 pixels.
                if let Row::Mask(id) = &self.selected
                    && let Some(mask) = self.document.mask_mut(*id)
                {
                    mask.smoothing = position * 32.0;
                }
            }
            SliderId::MaskGrow => {
                // The slider's middle is the mask as computed; its ends
                // shrink and grow the mask by the most, in half pixels.
                if let Row::Mask(id) = &self.selected
                    && let Some(mask) = self.document.mask_mut(*id)
                {
                    let most = SharedMask::MOST_GROW;
                    mask.grow = ((position * 2.0 - 1.0) * most * 2.0).round() / 2.0;
                }
            }
            SliderId::ObjectSize | SliderId::ObjectSoftness => {
                if let Row::Mask(id) = &self.selected
                    && let Some(of) = self
                        .document
                        .mask_mut(*id)
                        .and_then(|mask| mask.objects.as_mut())
                {
                    match slider {
                        SliderId::ObjectSize => {
                            of.size = super::sky_objects::object_size_at(position)
                        }
                        _ => of.softness = (position.clamp(0.0, 1.0) * 100.0).round() / 100.0,
                    }
                }
            }
            SliderId::ColorHue => {
                // A whole turn of the color wheel, in tenths of a degree.
                self.change_mask_color(|range| range.hue = mask_hue_at(position));
            }
            SliderId::ColorWidth => {
                self.change_mask_color(|range| range.width = (1.0 + position * 359.0).round());
            }
            SliderId::ColorSaturationLow => self.change_mask_color(|range| {
                let low = (position * 100.0).round() / 100.0;
                range.saturation = [low, range.saturation[1].max(low)];
            }),
            SliderId::ColorSaturationHigh => self.change_mask_color(|range| {
                let high = (position * 100.0).round() / 100.0;
                range.saturation = [range.saturation[0].min(high), high];
            }),
            SliderId::ColorBrightnessLow => self.change_mask_color(|range| {
                let low = (position * 100.0).round() / 100.0;
                range.brightness = [low, range.brightness[1].max(low)];
            }),
            SliderId::ColorBrightnessHigh => self.change_mask_color(|range| {
                let high = (position * 100.0).round() / 100.0;
                range.brightness = [range.brightness[0].min(high), high];
            }),
            SliderId::ColorSoftness => {
                self.change_mask_color(|range| range.softness = (position * 100.0).round() / 100.0);
            }
            SliderId::StarStretch => {
                if let Some((id, _, _)) = self.star_stretch() {
                    self.set_star_stretch_amount(id, position * 8.0);
                }
            }
            SliderId::StarPreserveHighlights => {
                if let Some((id, _, _)) = self.star_stretch() {
                    self.set_star_setting(
                        id,
                        crate::studio_model::STAR_PRESERVE_HIGHLIGHTS,
                        f64::from(position),
                    );
                }
            }
            SliderId::StarCatalogColor => {
                if let Row::Layer(id) = &self.selected
                    && let Some(layer) = self.document.layer_mut(*id)
                {
                    layer.star_catalog_color =
                        position * crate::studio_model::STAR_CATALOG_COLOR_MOST;
                }
            }
            SliderId::StarHeadroomFrom | SliderId::StarHeadroomAmount => {
                if let Some((id, _, _)) = self.star_stretch() {
                    let (key, value) = if slider == SliderId::StarHeadroomFrom {
                        (
                            crate::studio_model::STAR_HEADROOM_FROM,
                            0.1 + 0.85 * f64::from(position),
                        )
                    } else {
                        (
                            crate::studio_model::STAR_HEADROOM_AMOUNT,
                            f64::from(position),
                        )
                    };
                    self.set_star_setting(id, key, value);
                }
            }
            SliderId::StarReduction => {
                if let Row::Layer(id) = &self.selected
                    && let Some(layer) = self.document.layer_mut(*id)
                {
                    layer.star_reduction = position;
                }
            }
            SliderId::Opacity | SliderId::Hue | SliderId::Saturation => {
                // A step's opacity, when a step is selected.
                if let (SliderId::Opacity, Some(step)) = (slider, self.selected_step()) {
                    self.document.set_step_opacity(step, position);
                    return;
                }
                let Row::Layer(id) = &self.selected else {
                    return;
                };
                let id = *id;
                if slider == SliderId::Opacity {
                    if let Some(layer) = self.document.layer_mut(id) {
                        layer.opacity = position;
                    }
                    return;
                }
                self.set_tone(id, slider == SliderId::Hue, position);
            }
        }
    }

    /// Sets a layer's hue or its saturation from a slider position, from 0
    /// to 1. The color keeps its brightness, which is the layer's share of
    /// the layers' sum.
    fn set_tone(&mut self, id: Uuid, hue_moved: bool, position: f32) {
        let Some(layer) = self.layer(id) else {
            return;
        };
        let (hue, saturation, _) = self.layer_tone(layer.color.unwrap_or([1.0; 3]));
        // A gray keeps the hue last set for it, which its color cannot.
        let hue = if saturation > 0.0 {
            hue
        } else {
            self.gray_hues.get(&id).copied().unwrap_or(hue)
        };
        let (hue, saturation) = if hue_moved {
            (layer_hue_at(position), saturation)
        } else {
            (hue, position)
        };
        self.set_layer_tone(id, hue, saturation);
    }

    /// Sets a layer's hue, in degrees, and its saturation, from 0 to 1. The
    /// color keeps its brightness, and its name follows its new color.
    pub(super) fn set_layer_tone(&mut self, id: Uuid, hue: f32, saturation: f32) {
        let Some(layer) = self.layer(id) else {
            return;
        };
        let (_, _, value) = self.layer_tone(layer.color.unwrap_or([1.0; 3]));
        let color = self.tone_color(hue, saturation, value);
        if saturation > 0.0 {
            self.gray_hues.remove(&id);
        } else {
            self.gray_hues.insert(id, hue);
        }
        self.color_layer(id, color);
    }

    /// Gives layer `id` the color `color`. A layer that shows an input is
    /// named for the input and the color, as the picture names the input
    /// ([`Document::input_layer_name`]).
    ///
    /// [`Document::input_layer_name`]: crate::studio_model::Document::input_layer_name
    pub(super) fn color_layer(&mut self, id: Uuid, color: [f32; 3]) {
        let Some(layer) = self.layer(id) else {
            return;
        };
        let name = match &layer.source {
            LayerSource::Band { band } => {
                Some(self.document.input_layer_name(band, color, layer.blend))
            }
            _ => None,
        };
        let Some(layer) = self.document.layer_mut(id) else {
            return;
        };
        layer.color = Some(color);
        if let Some(name) = name {
            layer.name = name;
        }
    }

    // ---- widgets the panes share ----------------------------------------

    /// A text button. `on` draws it as the selected choice.
    pub(super) fn button(
        label: impl Into<SharedString>,
        id: impl Into<gpui::ElementId>,
        on: bool,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .bg(rgb(if on { SELECTED } else { CONTROL }))
            .child(label.into())
    }

    /// A button that changes the document or the view, then redraws.
    pub(super) fn act(
        label: impl Into<SharedString>,
        id: impl Into<gpui::ElementId>,
        on: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        Self::button(label, id, on).on_click(cx.listener(move |this, _, _, cx| {
            this.open_menu = None;
            action(this);
            this.refresh_canvas();
            cx.stop_propagation();
            cx.notify();
        }))
    }

    /// The name of a few controls.
    pub(super) fn heading(text: impl Into<SharedString>) -> gpui::Div {
        div()
            .pt_2()
            .text_color(rgb(QUIET))
            .text_xs()
            .child(text.into())
    }

    /// A line of quiet small text.
    pub(super) fn note(text: impl Into<SharedString>) -> gpui::Div {
        div().text_xs().text_color(rgb(QUIET)).child(text.into())
    }

    pub(super) fn slider(&self, id: SliderId, value: f32, cx: &mut Context<Self>) -> AnyElement {
        self.slider_positions.borrow_mut().insert(id, value);
        let bounds = self
            .slider_bounds
            .borrow_mut()
            .entry(id)
            .or_default()
            .clone();
        div()
            .flex_1()
            .h(px(20.0))
            .relative()
            .child(
                canvas(move |measured, _, _| bounds.set(measured), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(9.0))
                    .h(px(2.0))
                    .w_full()
                    .bg(rgb(0x4a4f57)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(3.0))
                    .left(relative(value.clamp(0.0, 1.0) * 0.96))
                    .w(px(8.0))
                    .h(px(14.0))
                    .rounded_sm()
                    .bg(rgb(TEXT)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.drag = Some(Drag::Slider(id));
                    this.grab_slider(id, event.position.x, event.modifiers.shift);
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// A slider with its label and value in front of it.
    pub(super) fn labelled_slider(
        &self,
        label: String,
        id: SliderId,
        value: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (name, shown) = self.typed_label(label, id, cx);
        Self::slider_row(name.into(), self.slider(id, value, cx), shown)
    }

    /// One line that is always on screen: what is being edited, what it
    /// applies to, and what the tool in hand will change. Editing a mask is
    /// marked, because a stroke then changes where layers show and not the
    /// picture itself.
    /// What is being edited, for the line above the canvas: its name, and
    /// in a few words what it is and what it changes.
    fn editing_words(&self) -> (String, String) {
        let layer_words = |id: &Uuid| -> (String, String) {
            match self.layer(*id) {
                None => ("A layer that is gone".to_string(), String::new()),
                Some(layer) => {
                    let kind = match &layer.source {
                        LayerSource::Adjust { .. } | LayerSource::Adjustment { .. } => {
                            "adjustment of the layers beneath it"
                        }
                        LayerSource::Group => "group",
                        _ => "layer",
                    };
                    (layer.name.clone(), kind.to_string())
                }
            }
        };
        let step_name = |id: &Uuid| {
            self.document
                .step(*id)
                .map_or("A step that is gone", |(_, step)| step.kind.name())
                .to_string()
        };
        match &self.selected {
            Row::Input(channel) => (
                self.document.input_label(channel),
                "input, after its steps".to_string(),
            ),
            Row::InputGroup { .. } => (
                self.selected.name(&self.document).unwrap_or_default(),
                format!("group · {} shown", self.selected.words(&self.document)),
            ),
            Row::InputStack(channel) => (
                self.document.input_stack_label(channel),
                format!("{}, before any step", self.document.input_label(channel)),
            ),
            Row::InputStep { channel, step } => {
                let found = self.document.step(*step).map(|(_, step)| step);
                let shared = found.is_some_and(|step| step.band.is_none());
                let of = if let Some(group) = found.and_then(|step| self.group_applies_to(step)) {
                    group
                } else if shared {
                    "every input".to_string()
                } else {
                    format!("{} only", self.document.input_label(channel))
                };
                (step_name(step), of)
            }
            Row::Layer(id) => layer_words(id),
            Row::LayerStep { layer, step } => {
                (step_name(step), format!("{} only", layer_words(layer).0))
            }
            Row::Mask(id) => (
                self.document
                    .mask(*id)
                    .map_or("A mask that is gone".to_string(), |mask| mask.name.clone()),
                format!(
                    "mask shared by {}",
                    counted(self.document.layers_using_mask(*id).count(), "layer")
                ),
            ),
            Row::LayerMask(id) => super::mask_view::context_words(&self.document, *id),
            Row::Combined => ("Combined picture".to_string(), "every layer".to_string()),
            Row::Final => (
                "Final picture".to_string(),
                "every layer and step".to_string(),
            ),
        }
    }

    fn context_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (what, of) = self.editing_words();
        let on_a_mask = matches!(self.selected, Row::Mask(_) | Row::LayerMask(_));
        let tool = match (self.tool, &self.selected) {
            (Tool::Pan, _) => None,
            (Tool::Brush, _) if self.brush_removes => Some("Brush erases its mask".to_string()),
            (Tool::Brush, Row::Mask(_)) => Some("Brush adds to this mask".to_string()),
            (Tool::Brush, _) => Some("Brush paints where it applies".to_string()),
            (Tool::Heal, _) => Some("Heal adds a step here".to_string()),
            (Tool::Crop, _) => Some(
                "Drag a handle to resize the frame, inside it to move it, outside it to rotate"
                    .to_string(),
            ),
            (Tool::Protect, _) => {
                Some("Drag a region for the background fit to leave out".to_string())
            }
            (Tool::Highlight, _) => Some("Drag to highlight part of the picture".to_string()),
            (Tool::Gradient, _) if self.gradient_removes => {
                Some("Gradient takes away from its mask".to_string())
            }
            (Tool::Gradient, _) => Some("Gradient limits where it applies".to_string()),
        };
        let marked = on_a_mask || self.tool == Tool::Brush;
        div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .min_h(px(40.0))
            .flex_wrap()
            .py_1()
            .bg(rgb(if marked { MASK_CONTEXT } else { BACKGROUND }))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(if marked { TEXT } else { QUIET }))
                    .child(if marked { "Editing a mask" } else { "Editing" }),
            )
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .child(what),
            )
            .children((!of.is_empty()).then(|| {
                div()
                    .text_xs()
                    .whitespace_nowrap()
                    .text_color(rgb(QUIET))
                    .child(of)
            }))
            .children(tool.map(|tool| div().text_xs().child(tool)))
            .children(
                self.picking_words()
                    .map(|words| div().text_xs().child(words)),
            )
            .children(
                self.stroke_refused
                    .clone()
                    .filter(|_| self.tool == Tool::Brush)
                    .map(|why| div().text_xs().child(why)),
            )
            .child(self.run_controls(cx))
    }

    // ---- the bar over the canvas ----------------------------------------

    /// Starts renaming the picture: the name in the top bar becomes a field
    /// holding the current name.
    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self
            .rename_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        // A picture named from a hash starts with an empty field.
        self.renaming = Some(
            if crate::studio_model::is_generated_name(&self.document.name) {
                String::new()
            } else {
                self.picture_name()
            },
        );
        focus.focus(window, cx);
    }

    /// Renames the picture, as the person typed it. An empty name keeps
    /// the old one. The rename is an edit: it can be undone, and it is
    /// saved, to the server too.
    pub(super) fn rename_picture(&mut self, name: &str) -> Result<(), String> {
        let name: String = name
            .chars()
            .filter(|letter| !letter.is_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(MAX_PICTURE_NAME)
            .collect();
        if name.is_empty() {
            return Err("A picture needs a name".to_string());
        }
        if name != self.document.name {
            self.document.name = name;
            self.note_edit();
            self.save_document();
        }
        Ok(())
    }

    /// The picture's name, which a click turns into a field to rename it.
    pub(super) fn name_field(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(typed) = self.renaming.clone() else {
            return div()
                .id("picture-name")
                .max_w(px(280.0))
                .truncate()
                .tooltip(super::top_bar::tip(self.picture_name(), "Click to rename"))
                .px_2()
                .py_1()
                .rounded_sm()
                .cursor_text()
                .hover(|name| name.bg(rgb(CONTROL)))
                .child(self.picture_name())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.start_rename(window, cx);
                    cx.notify();
                }))
                .into_any_element();
        };
        let focus = self
            .rename_focus
            .clone()
            .unwrap_or_else(|| cx.focus_handle());
        let focused = focus.is_focused(window);
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id("picture-name-field")
                    .track_focus(&focus)
                    .min_w(px(220.0))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(CONTROL))
                    .border_1()
                    .border_color(rgb(SELECTED))
                    .cursor_text()
                    .child(format!("{typed}{}", if focused { "▏" } else { "" }))
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        let keystroke = &event.keystroke;
                        let Some(field) = this.renaming.as_mut() else {
                            return;
                        };
                        if keystroke.modifiers.secondary(cx) && keystroke.key == "v" {
                            if let Some(text) =
                                cx.read_from_clipboard().and_then(|item| item.text())
                            {
                                field.push_str(text.trim());
                            }
                        } else if keystroke.key == "backspace" {
                            if keystroke.modifiers.alt || keystroke.modifiers.secondary(cx) {
                                field.clear();
                            } else {
                                field.pop();
                            }
                        } else if keystroke.key == "enter" {
                            let typed = field.clone();
                            match this.rename_picture(&typed) {
                                Ok(()) => this.renaming = None,
                                Err(reason) => this.say(&reason),
                            }
                        } else if keystroke.key == "escape" {
                            this.renaming = None;
                        } else if !keystroke.modifiers.secondary(cx)
                            && !keystroke.modifiers.control
                            && let Some(letters) = &keystroke.key_char
                        {
                            field.push_str(letters);
                        } else {
                            return;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(Self::note(
                "Press Return to rename, or Esc to cancel".to_string(),
            ))
            .into_any_element()
    }

    /// The editor already has a strip below the toolbar. Keep progress
    /// and Stop here so starting a run does not reflow the toolbar or
    /// change the canvas bounds. Other pages have only the toolbar.
    fn shows_context(&self) -> bool {
        !self.start_shown() && !self.settings_shown() && !self.video.open
    }

    fn run_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        let progress = self.run_progress();
        div()
            .flex_1()
            .min_w(px(if self.shows_context() || progress.is_some() {
                300.0
            } else {
                0.0
            }))
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_xs()
                    .text_color(rgb(QUIET))
                    .when_some(progress, |status, (what, share, elapsed)| {
                        let seconds = elapsed.as_secs();
                        status
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Self::progress_bar(120.0, share, elapsed))
                            .child(format!("{}:{:02}", seconds / 60, seconds % 60))
                            .child(div().min_w_0().truncate().child(what))
                    })
                    .when(
                        !self.is_running() && self.run_status().starts_with("Not "),
                        |status| status.child(self.run_status().to_string()),
                    ),
            )
            .when(self.is_running(), |bar| {
                bar.child(Self::act("Stop", "stop-run", false, cx, |this| {
                    this.stop_run()
                }))
            })
            // Steps changed while the tools run: one more run can follow.
            .when(self.is_running() && self.run_is_queued(), |bar| {
                bar.child(
                    div()
                        .pr_2()
                        .text_xs()
                        .whitespace_nowrap()
                        .child("Runs again when this run ends"),
                )
            })
            .when(
                self.is_running() && !self.run_is_queued() && self.changed_during_run(),
                |bar| {
                    bar.child(
                        div()
                            .pr_2()
                            .text_xs()
                            .whitespace_nowrap()
                            .child("Changed since this run started"),
                    )
                    .child(Self::act(
                        "Run again after",
                        "run-again-bar",
                        false,
                        cx,
                        |this| this.run_tools(),
                    ))
                },
            )
            // Tools changed since the store was prepared: the picture shows
            // the store's tools until they run.
            .when_some(
                (!self.is_running() && self.store_opening.is_none() && self.cannot_run().is_none())
                    .then(|| {
                        let mut names: Vec<String> = self
                            .inputs_to_run()
                            .iter()
                            .map(|input| self.document.input_label(input))
                            .collect();
                        names.extend(self.late_to_run().into_iter().map(|step| step.words));
                        names
                    })
                    .filter(|names| !names.is_empty()),
                |bar, names| {
                    // The tools run on their own a moment after a change.
                    // A run that was stopped or failed, or with automatic
                    // runs off, waits for the button.
                    let automatic = self.auto_run.on && !self.auto_run.gave_up(self.run_needed());
                    bar.child(
                        div()
                            .id("pending-tools")
                            .pr_2()
                            .text_xs()
                            .min_w_0()
                            .truncate()
                            .tooltip(super::top_bar::tip("Tools to run", names.join(", ")))
                            .child(if automatic {
                                format!("About to run: {}", names.join(", "))
                            } else {
                                format!("Tools to run: {}", names.join(", "))
                            }),
                    )
                    .child(Self::act(
                        "Run tools",
                        "run-tools-bar",
                        true,
                        cx,
                        |this| this.run_tools(),
                    ))
                },
            )
    }

    fn top_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            // Let complete groups wrap, including the run controls and the
            // extra inspection buttons that can appear while editing.
            .min_h(px(44.0))
            .py(px(6.0))
            .flex_wrap()
            .w_full()
            .relative()
            // The list of problems and of what is under way, over the
            // canvas.
            .children(
                self.problems_panel(cx)
                    .map(|panel| gpui::deferred(panel).with_priority(2)),
            )
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .bg(rgb(PANE))
            // The picture, history, the view, HDR and inspection, in
            // groups: see `top_bar.rs`.
            .children(self.bar_controls(window, cx))
            .when(!self.shows_context(), |bar| {
                bar.child(self.run_controls(cx))
            })
            .children(self.update_button(cx))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .ml_auto()
                    .when(self.has_picture(), |tools| {
                        tools.child(self.problems_mark(cx))
                    })
                    .child(self.settings_button(cx))
                    .child(Self::help_button(cx)),
            )
    }

    /// One label per pane, drawn in the pane's top left corner: what the
    /// pane shows, what it leaves out, and a button that keeps it there
    /// while the selection moves.
    fn pane_labels(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let scale = self.scale_factor.max(1.0);
        type Drawn = ([u32; 4], Vec<String>, usize, Option<Place>);
        let drawn: Vec<Drawn> = self.canvas.read(|shared| {
            let canvas = &shared.canvas;
            (0..canvas.scenes.len())
                .map(|index| {
                    let scene = &canvas.scenes[index];
                    (
                        canvas.pane_rects(index).1,
                        scene.omitted.clone(),
                        shared.gpu_left_out(index).len(),
                        scene.place.clone(),
                    )
                })
                .collect()
        });
        self.places
            .iter()
            .zip(drawn)
            .enumerate()
            .map(|(index, (wanted, (rect, omitted, gpu_left_out, drawn)))| {
                let pinned = self.pins.get(index).is_some_and(Option::is_some);
                let place = wanted.clone();
                let (shown, coming) = pane_caption(wanted, drawn);
                let coming = coming.map(|next| format!("Drawing {}…", next.label(&self.document)));
                // Seiza names what the GPU leaves out by its own layer
                // numbers, which a person does not see, so the label counts
                // them; the control socket lists them.
                let left_out = left_out_lines(&omitted, gpu_left_out);
                div()
                    .absolute()
                    .left(px(rect[0] as f32 / scale + 6.0))
                    .top(px(rect[1] as f32 / scale + 6.0))
                    .max_w(px((rect[2] as f32 / scale - 12.0).max(40.0)))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(gpui::rgba(0x16181cd0))
                    .text_xs()
                    // A press on a label is not a press on the canvas.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(shown.name(&self.document))
                            .children(self.stretch_marker(index, &shown, cx))
                            .child(Self::act(
                                if pinned { "Pinned" } else { "Pin" },
                                ("pin", index),
                                pinned,
                                cx,
                                move |this| {
                                    if let Some(pin) = this.pins.get_mut(index) {
                                        *pin = if pin.is_some() {
                                            None
                                        } else {
                                            Some(place.clone())
                                        };
                                    }
                                },
                            )),
                    )
                    .children(coming.map(Self::note))
                    .children(left_out.into_iter().map(Self::note))
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale_factor = window.scale_factor();
        let title = format!("{} — PSF Studio", self.picture_name());
        if self.window_title != title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        // The window forgets the video frames it no longer shows.
        for frame in self.video.take_stale() {
            let _ = window.drop_image(frame);
        }
        // The selected Stack row's maps are read here, so they follow the
        // row however it was selected.
        self.follow_stack_maps();
        for picture in self.take_stale_stack_maps() {
            let _ = window.drop_image(picture);
        }
        let scale_factor = self.scale_factor;
        let handle = self.canvas.clone();
        let canvas_bounds = self.canvas_bounds.clone();
        let highlight_marks = self.highlight_marks();
        let highlight_labels = Self::highlight_labels(&highlight_marks);

        // While the video mode's preview is where the canvas is laid out,
        // the canvas is not laid out here.
        let bitmap = if self.video_on_canvas() {
            None
        } else {
            self.canvas_element()
        };
        // A typed value being placed takes one try for each drawing.
        if self.follow_slider_search() {
            cx.notify();
        }
        // The sliders drawn now record their labels and ranges again, so a
        // slider that is no longer drawn has none.
        self.slider_labels.borrow_mut().clear();
        self.slider_ranges.borrow_mut().clear();
        let server_panel = self.server_panel(window, cx);
        let view_stretch = self.view_stretch_panel(window, cx);
        let proof_panel = self.proof_panel(window, cx);
        let large_histogram = self.histogram_popover();
        let layer_menu = self.layer_menu_popup(cx);
        let step_menu = self.step_menu_popup(cx);
        let save_menu = self.save_menu_popup(cx);
        let color_picker = self.color_picker_popup(window, cx);
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .text_sm()
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .track_focus(&self.focus)
            // While an expression is being edited, Undo and Redo apply to
            // its text and the document stays as it is. An editor without
            // the keyboard focus is not being edited.
            .on_action(cx.listener(|this, _: &super::Undo, window, cx| {
                match this.math_edit_in_focus(window) {
                    Some(edit) => {
                        edit.undo();
                    }
                    None => this.undo(),
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &super::Redo, window, cx| {
                match this.math_edit_in_focus(window) {
                    Some(edit) => {
                        edit.redo();
                    }
                    None => this.redo(),
                }
                cx.notify();
            }))
            // The bracket keys size and feather the brush in hand. A text
            // field takes its keys first and stops them there.
            .on_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, cx| {
                // Space let go gives back the tool it took.
                if this.release_space(&event.keystroke) {
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                // The video mode plays and steps with the keyboard.
                if this.press_video_key(&event.keystroke) {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // With the Crop tool in hand, Return commits the crop and
                // Escape cancels it.
                if this.press_crop_key(&event.keystroke) {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // Escape gives up an armed eyedropper, or else closes the
                // View stretch or Proof panel.
                let escape = event.keystroke.key == "escape";
                let closes = escape
                    && (this.layer_menu.is_some()
                        || this.color_picker.is_some()
                        || this.step_menu.is_some()
                        || this.save_menu.is_some()
                        || this.picking.is_some()
                        || this.view_stretch_open
                        || this.proof_open
                        || this.problems_open);
                if escape && this.problems_open {
                    // The list of problems closes first.
                    this.problems_open = false;
                } else if escape && this.color_picker.take().is_some() {
                    // The color picker closes first.
                } else if escape && this.layer_menu.take().is_some() {
                    // Then the layer menu.
                } else if escape && this.save_menu.take().is_some() {
                    // The save mark's menu closes like the others.
                } else if escape && this.step_menu.take().is_some() {
                    // So does a step's.
                } else if escape && this.picking.is_some() {
                    this.arm_pick(None);
                } else if escape {
                    this.view_stretch_open = false;
                    this.proof_open = false;
                }
                if closes
                    || this.press_brush_key(&event.keystroke)
                    || this.press_zoom_key(&event.keystroke)
                    || this.press_space(&event.keystroke)
                    || this.press_shortcut(&event.keystroke, window, cx)
                {
                    this.follow_second_wanted(cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(self.top_bar(window, cx))
            // The strip says which row is being edited; the start page
            // covers the rows.
            // The video mode edits no row.
            .when(
                self.shows_context(),
                |page| page.child(self.context_strip(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .relative()
                    .flex()
                    .overflow_hidden()
                    .when(!self.panels_hidden, |page| {
                        page.child(self.tree(cx)).child(self.tree_edge(cx))
                    })
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .flex_col()
                            // The settings of the tool in hand, above the
                            // strip the tool is chosen from.
                            .child(self.tool_options_bar(cx))
                            .child(
                                div()
                                    .flex_1()
                                    .w_full()
                                    .flex()
                                    .overflow_hidden()
                                    // The tools, beside the canvas they act on.
                                    .child(self.tool_strip(cx))
                                    .child(
                                        div().flex_1().h_full().flex().flex_col().child(
                                            div()
                                                .flex_1()
                                                .w_full()
                                                .relative()
                                                .children(bitmap)
                                                .child(
                                                    // In front of the picture, so
                                                    // GPUI receives the mouse there. It
                                                    // also reports the canvas's size.
                                                    div()
                                                        .absolute()
                                                        .size_full()
                                                        .top_0()
                                                        .left_0()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(Self::canvas_down),
                                                        )
                                                        .on_mouse_move(
                                                            cx.listener(Self::mouse_move),
                                                        )
                                                        .on_mouse_up(
                                                            MouseButton::Left,
                                                            cx.listener(Self::mouse_up),
                                                        )
                                                        .on_scroll(cx.listener(Self::scroll))
                                                        .capture_pinch(cx.listener(Self::pinch))
                                                        // An armed eyedropper shows in the pointer.
                                                        .when(self.picking.is_some(), |area| {
                                                            area.cursor(
                                                                gpui::CursorStyle::Crosshair,
                                                            )
                                                        })
                                                        .child(
                                                            canvas(
                                                                move |bounds, _, _| {
                                                                    canvas_bounds.set(bounds);
                                                                    let size = (
                                                                        (f32::from(
                                                                            bounds.size.width,
                                                                        ) * scale_factor)
                                                                            .round()
                                                                            as u32,
                                                                        (f32::from(
                                                                            bounds.size.height,
                                                                        ) * scale_factor)
                                                                            .round()
                                                                            as u32,
                                                                    );
                                                                    let known =
                                                                        handle.read(|shared| {
                                                                            shared
                                                                                .canvas
                                                                                .surface_size
                                                                        });
                                                                    if known != size {
                                                                        handle.edit(|canvas| {
                                                                            canvas.surface_size =
                                                                                size
                                                                        });
                                                                    }
                                                                },
                                                                // Highlights, over the picture:
                                                                // yellow dots on dark ones.
                                                                move |bounds, _, window, _| {
                                                                    for (size, color) in [
                                                                        (4.0, super::highlight::MARK_EDGE),
                                                                        (2.0, super::highlight::MARK),
                                                                    ] {
                                                                        for at in highlight_marks
                                                                            .iter()
                                                                            .flat_map(|mark| &mark.outline)
                                                                        {
                                                                            window.paint_quad(gpui::fill(
                                                                                gpui::Bounds::new(
                                                                                    gpui::point(
                                                                                        bounds.origin.x + px(at[0] - size / 2.0),
                                                                                        bounds.origin.y + px(at[1] - size / 2.0),
                                                                                    ),
                                                                                    gpui::size(px(size), px(size)),
                                                                                ),
                                                                                gpui::rgb(color),
                                                                            ));
                                                                        }
                                                                    }
                                                                },
                                                            )
                                                            .size_full(),
                                                        )
                                                        .children(highlight_labels)
                                                        .children(self.pane_labels(cx))
                                                        .children(self.signal_legend(cx))
                                                        .children(self.loupe_panel())
                                                        .children(self.canvas_progress())
                                                        .children(self.mcp_feed_panel(
                                                            super::mcp_feed::FeedCorner::Top,
                                                            cx,
                                                        )),
                                                )
                                                // Setup covers the canvas, so
                                                // the list of MCP edits is drawn
                                                // over Setup too.
                                                .when(self.setup_open, |area| {
                                                    area.child(self.setup_view(cx)).children(
                                                        self.mcp_feed_panel(
                                                            super::mcp_feed::FeedCorner::Bottom,
                                                            cx,
                                                        ),
                                                    )
                                                }),
                                        ),
                                    ),
                            ),
                    )
                    .when(!self.panels_hidden, |page| {
                        page.child(self.panel_edge(cx)).child(self.inspector(cx))
                    })
                    // The video mode covers the canvas and the panels
                    // beside it.
                    .when(self.video.open, |area| {
                        area.child(self.video_view(cx)).children(
                            self.mcp_feed_panel(super::mcp_feed::FeedCorner::Bottom, cx)
                                .filter(|_| !self.start_shown() && !self.settings_shown()),
                        )
                    })
                    // The start page and the page of a stacking run cover
                    // the canvas, so the list of MCP edits is drawn over
                    // them too.
                    .when(self.start_shown(), |area| {
                        area.child(self.start_page(window.viewport_size().width.into(), cx)).children(
                            self.mcp_feed_panel(super::mcp_feed::FeedCorner::Bottom, cx)
                                .filter(|_| !self.settings_shown()),
                        )
                    })
                    // Settings covers the start page too.
                    .when(self.settings_shown(), |area| {
                        area.child(self.settings_page(cx))
                    }),
            )
            .children(large_histogram)
            .children(layer_menu)
            .children(step_menu)
            .children(color_picker)
            .children(save_menu)
            .children(view_stretch)
            .children(proof_panel)
            .children(server_panel)
    }
}

/// The brush strokes among a mask's parts, as the segments the canvas
/// draws over the image. A gradient is not a segment.
fn stroke_segments(parts: Vec<seiza_compose::picture::MaskPart>) -> Vec<Segment> {
    parts
        .into_iter()
        .filter_map(|part| match part {
            seiza_compose::picture::MaskPart::Stroke(segment) => Some(segment),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_document_past_one_gpu_draw_leaves_nothing_out() {
        use super::{flow_document, scene};
        use crate::canvas::Mark;
        use crate::store_tiles::Bands;
        use crate::studio_model::{
            MaskRecord, PaintedMask, Place, StepKind, StepRecord, Stroke, StrokeMode,
        };
        use seiza_compose::gpu::{MAX_FINISH_STEPS, MAX_HEALS, MAX_LAYERS, MAX_MASKS};
        let inputs = ["ha".to_string(), "oiii".to_string()];
        let mut document = flow_document(&inputs);
        let mut bands = Bands::default();
        bands.names = inputs.to_vec();
        bands.tile_band = vec![0, 1];
        bands.steps = vec![Vec::new(), Vec::new()];
        let draw = |document: &crate::studio_model::Document| {
            let mut drawn = scene(
                document,
                &bands,
                &Place::Final.view(),
                0,
                None,
                &mut crate::output_stretch::ResolvedChains::default(),
                &[],
            )
            .0;
            drawn.omitted.sort();
            drawn
        };
        let stroke = |at: f32| Stroke {
            points: vec![[at, at]],
            radius: 4.0,
            hardness: 0.5,
            mode: StrokeMode::Add,
            opacity: None,
        };
        // What the document's own steps leave out with these test bands.
        let before = draw(&document).omitted;
        // More Tone steps, each with a painted mask, and heals than one
        // draw holds.
        let steps = MAX_LAYERS + MAX_FINISH_STEPS;
        for at in 0..steps {
            let tone = StepRecord::new(StepKind::Operation {
                operation: crate::tone_step::OPERATION.to_string(),
                accepts: crate::image_steps::Accepts::Display,
                settings: crate::tone_step::new_settings(),
            });
            let layer = document.add_picture_step(tone);
            document.layer_mut(layer).unwrap().mask = Some(MaskRecord::Painted(PaintedMask {
                strokes: vec![stroke(at as f32)],
                ..Default::default()
            }));
        }
        for at in 0..=MAX_HEALS {
            document.add_picture_step(StepRecord::new(StepKind::Heal {
                matched: None,
                stroke: stroke(at as f32 + 40.0),
                offset: [8, 0],
                shift: vec![0.0; 3],
            }));
        }
        let on_top = draw(&document);
        assert_eq!(on_top.omitted, before);
        assert!(on_top.finish.len() > MAX_FINISH_STEPS + MAX_HEALS);
        assert!(on_top.masks.len() > MAX_MASKS);
        // With an input on top of them, the steps are layers of the stack.
        let input = document
            .layers()
            .iter()
            .find(|layer| layer.source.shows_pixels())
            .unwrap()
            .id;
        document.place_layer(input, document.layers().len() - 1, None);
        let beneath = draw(&document);
        assert_eq!(beneath.omitted, before);
        let marked = beneath
            .layers
            .iter()
            .filter(|layer| matches!(layer.mark, Mark::Step(_)))
            .count();
        assert!(marked > MAX_LAYERS, "{marked} steps in the stack");
    }

    /// Every operation PSF Studio adds a step of is listed in the core
    /// crate with where its starting values come from, and a new step is
    /// written with those values.
    #[test]
    fn every_step_studio_adds_starts_with_the_core_crates_settings() {
        use crate::studio_model::{
            flow_operations, starting_settings, Source, StepKind, STEP_OPERATIONS,
        };
        let added = super::ADJUSTMENTS
            .iter()
            .map(|(name, _)| *name)
            .chain(
                super::super::inspector::FINISH_STEPS
                    .iter()
                    .map(|(name, _)| *name),
            )
            .chain([
                flow_operations::STRETCH,
                flow_operations::OUTPUT_STRETCH,
                flow_operations::STAR_STRETCH,
                flow_operations::DECONVOLUTION,
                flow_operations::BACKGROUND,
                flow_operations::EMISSION,
                flow_operations::SHARPENING,
                flow_operations::NOISE_REDUCTION,
                flow_operations::STAR_REMOVAL,
            ]);
        for name in added {
            let Some(source) = STEP_OPERATIONS
                .iter()
                .find(|listed| listed.name == name)
                .map(|listed| &listed.source)
            else {
                panic!("{name} has no starting settings in the core crate");
            };
            let step = super::operation(name, crate::image_steps::Accepts::Either);
            let StepKind::Operation { settings, .. } = &step.kind else {
                panic!("{name} is not an operation");
            };
            assert_eq!(settings, &starting_settings(name), "{name}");
            // A tool's settings start from its provider's schema.
            assert_eq!(
                settings.is_object(),
                *source != Source::ProviderSchema,
                "{name}"
            );
        }
    }
}
