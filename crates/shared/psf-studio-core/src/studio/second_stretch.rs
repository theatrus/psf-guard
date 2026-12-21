//! A second stretch of one input, shown through a mask.
//!
//! One stretch seldom suits a whole picture: the curve that shows faint
//! nebula turns a galaxy's core or the middle of a bright nebula white.
//! A layer set to show its input before the input's Stretch steps
//! ([`LayerRecord::before_stretch`]) is stretched by its own Output
//! stretch alone. Over a layer that shows the same input after its Stretch
//! steps, and behind a mask of the bright core, it gives the core a
//! gentler curve while the rest of the picture keeps the first one.
//!
//! The two curves must give about the same brightness where the mask
//! fades out, or the join shows as a ring. Match at the edge measures the
//! picture there and sets the second stretch's Background so they do:
//! [`Document::second_stretch`] finds what it reads and changes, and
//! `psf_studio_scene::match_at_edge` does the measuring.

use serde_json::json;
use uuid::Uuid;

use super::document::{
    BlendMode, Document, LayerRecord, LayerSource, MaskRecord, MaskShape, SharedMask, StageKind,
    StepKind, StepRecord,
};
use super::flow::flow_operations;
use super::recipe::BRIGHT_CORE_MASK;
use crate::image_steps::Accepts;

/// The Background a second stretch starts with, before Match at the edge
/// has measured the picture: Seiza's own, which the other kinds of
/// stretch start the sky near.
pub const SECOND_STRETCH_BACKGROUND: f64 = 0.125;

/// The lowest and highest Background Match at the edge sets: the range of
/// the Masked stretch's Background slider.
pub const SECOND_STRETCH_BACKGROUNDS: (f64, f64) = (0.05, 0.5);

/// The Reach of the mask a second stretch is shown through. The mask is
/// the input's stretched sample raised to this power, so it is 0.73 where
/// the first stretch gives 0.9, 0.13 where it gives 0.5, and next to
/// nothing in the sky.
const CORE_MASK_REACH: f32 = 3.0;

/// How far that mask is smoothed, in pixels: as far as the Smoothing
/// slider goes, so the join is wide and soft.
const CORE_MASK_SMOOTHING: f32 = 32.0;

/// A layer that shows its input before the input's stretch, with the
/// stretch of its own that draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct SecondStretch {
    /// The layer, or the group of layers.
    pub layer: Uuid,
    /// The layer's own Output stretch that is on: the first, when it has
    /// several.
    pub step: Uuid,
    /// That stretch's Background, when it is a Masked stretch: the
    /// setting Match at the edge changes.
    pub background: Option<f64>,
    /// Whether the layer has a mask: its own, or a shared one.
    pub masked: bool,
}

/// What [`Document::add_core_stretch`] added.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreStretch {
    /// The new layer.
    pub layer: Uuid,
    /// The layer it lies over, which shows the same input after its
    /// Stretch steps.
    pub over: Uuid,
    /// The input both show.
    pub input: String,
    /// The new mask.
    pub mask: Uuid,
}

/// The name of the layer that is the second stretch of the input a
/// person reads as `label`.
fn core_layer_name(label: &str) -> String {
    format!("{label}, bright core")
}

/// The name of the mask that layer is shown through.
fn core_mask_name(label: &str) -> String {
    format!("{BRIGHT_CORE_MASK} of {label}")
}

fn own_output_stretch(layer: &LayerRecord) -> Option<&StepRecord> {
    layer
        .steps
        .iter()
        .find(|step| step.enabled && step.kind.name() == flow_operations::OUTPUT_STRETCH)
}

impl Document {
    fn layer_record(&self, id: Uuid) -> Option<&LayerRecord> {
        self.layers().iter().find(|layer| layer.id == id)
    }

    /// Whether `layer` can be set to show its input before the input's
    /// stretch: it shows an input, or is a group, and has an Output
    /// stretch of its own that is on. Without one nothing would stretch
    /// the layer, so the choice is not offered.
    pub fn offers_before_stretch(&self, layer: Uuid) -> bool {
        self.layer_record(layer).is_some_and(|layer| {
            matches!(layer.source, LayerSource::Band { .. } | LayerSource::Group)
                && own_output_stretch(layer).is_some()
        })
    }

    /// Sets whether `layer` shows its input before the input's stretch
    /// ([`LayerRecord::before_stretch`]). Returns whether the layer takes
    /// the choice: turning it off always does, and turning it on needs
    /// [`Self::offers_before_stretch`].
    pub fn set_before_stretch(&mut self, layer: Uuid, before: bool) -> bool {
        if before && !self.offers_before_stretch(layer) {
            return false;
        }
        self.layer_mut(layer)
            .map(|layer| layer.before_stretch = before)
            .is_some()
    }

    /// The second stretch `layer` gives its input: `None` unless the
    /// layer shows its input before the input's stretch and has an Output
    /// stretch of its own that is on.
    pub fn second_stretch(&self, layer: Uuid) -> Option<SecondStretch> {
        let layer = self
            .layer_record(layer)
            .filter(|layer| layer.before_stretch)?;
        let step = own_output_stretch(layer)?;
        let background = match &step.kind {
            StepKind::Operation { settings, .. } if settings["model"]["type"] == "masked" => {
                settings["model"]["target_background"].as_f64()
            }
            _ => None,
        };
        Some(SecondStretch {
            layer: layer.id,
            step: step.id,
            background,
            masked: layer.mask.is_some() || layer.painted_too.is_some(),
        })
    }

    /// Every second stretch in the picture, bottom first.
    pub fn second_stretches(&self) -> Vec<SecondStretch> {
        self.layers()
            .iter()
            .filter_map(|layer| self.second_stretch(layer.id))
            .collect()
    }

    /// Sets the Background of the Masked stretch that is `layer`'s second
    /// stretch, kept within [`SECOND_STRETCH_BACKGROUNDS`]. Returns
    /// whether the layer has such a stretch.
    pub fn set_second_stretch_background(&mut self, layer: Uuid, background: f64) -> bool {
        let Some(second) = self
            .second_stretch(layer)
            .filter(|second| second.background.is_some())
        else {
            return false;
        };
        let Some((_, step)) = self.step(second.step) else {
            return false;
        };
        let StepKind::Operation { settings, .. } = &step.kind else {
            return false;
        };
        let (least, most) = SECOND_STRETCH_BACKGROUNDS;
        let mut settings = settings.clone();
        settings["model"]["target_background"] = json!(background.clamp(least, most));
        self.set_step_settings(second.step, settings)
    }

    /// The layer a second stretch of a bright core goes over: the one
    /// layer of the picture's luminance part, when it shows an input that
    /// has a Stretch step that is on. Returns the part, the layer and the
    /// input.
    pub(super) fn core_stretch_place(&self) -> Option<(Uuid, Uuid, String)> {
        let (part, layer, input) = self.luminance_part()?;
        let stretched = self.stage(StageKind::Stretch).steps.iter().any(|step| {
            step.enabled
                && step.kind.name() == flow_operations::STRETCH
                && step.band.as_deref() == Some(input.as_str())
        });
        stretched.then_some((part, layer, input))
    }

    /// Whether a layer of the picture's luminance part shows its input
    /// before the input's stretch.
    pub(super) fn has_core_stretch(&self) -> bool {
        self.luminance_part()
            .is_some_and(|(part, _, _)| self.group_members(part).any(|layer| layer.before_stretch))
    }

    /// Makes the second stretches in `part` that show `old` show `new`,
    /// with the masks made for them. Returns the names of the layers
    /// changed.
    pub(super) fn move_core_stretches(&mut self, part: Uuid, old: &str, new: &str) -> Vec<String> {
        let (old_label, new_label) = (self.input_label(old), self.input_label(new));
        let found: Vec<(Uuid, Option<Uuid>)> = self
            .group_members(part)
            .filter(|layer| {
                layer.before_stretch
                    && matches!(&layer.source, LayerSource::Band { band } if band == old)
            })
            .map(|layer| {
                let mask = match &layer.mask {
                    Some(MaskRecord::Shared { mask, .. }) => Some(*mask),
                    _ => None,
                };
                (layer.id, mask)
            })
            .collect();
        let mut names = Vec::new();
        for (layer, mask) in found {
            if let Some(record) = self.layer_mut(layer) {
                record.source = LayerSource::Band {
                    band: new.to_string(),
                };
                if record.name == core_layer_name(&old_label) {
                    record.name = core_layer_name(&new_label);
                }
                names.push(record.name.clone());
            }
            // A mask of the old input alone was made for the layer.
            if let Some(mask) = mask
                && let Some(record) = self.mask_mut(mask)
                && record.expression.is_none()
                && record.inputs == [old.to_string()]
            {
                record.inputs = vec![new.to_string()];
                if record.name == core_mask_name(&old_label) {
                    record.name = core_mask_name(&new_label);
                }
            }
        }
        names
    }

    /// Gives the picture's luminance a second stretch for a bright core.
    ///
    /// A new layer goes over the luminance part's layer, in the part. It
    /// shows the same input before the input's Stretch steps, has a
    /// Masked stretch of its own, and is shown through a new mask of
    /// where the first stretch is near white, smoothed wide. So the core
    /// takes the Masked stretch and everything else keeps the first one.
    ///
    /// `None`, with nothing changed, when the picture has no place for
    /// it ([`Self::core_stretch_place`]).
    pub fn add_core_stretch(&mut self) -> Option<CoreStretch> {
        let (part, over, input) = self.core_stretch_place()?;
        let label = self.input_label(&input);
        let layer = self.add_layer_showing(&input, Some(part), 0.0, 0.0, BlendMode::Normal);
        // Right above the layer it covers, beneath any adjustment layer
        // of the part.
        let above = self.layers().iter().position(|known| known.id == over)? + 1;
        self.place_layer(layer, above, Some(part));
        let mut masked = super::starting_stretch("masked");
        masked["target_background"] = json!(SECOND_STRETCH_BACKGROUND);
        let step = StepRecord::new(StepKind::Operation {
            operation: flow_operations::OUTPUT_STRETCH.to_string(),
            accepts: Accepts::Display,
            settings: super::filled_settings(
                flow_operations::OUTPUT_STRETCH,
                &json!({ "model": masked }),
            ),
        });
        if self.insert_layer_step(layer, step).is_err() {
            self.remove_layer(layer);
            return None;
        }
        let mask = self.add_mask(SharedMask {
            name: core_mask_name(&label),
            shape: MaskShape::Value,
            reach: CORE_MASK_REACH,
            smoothing: CORE_MASK_SMOOTHING,
            ..SharedMask::new(vec![input.clone()])
        });
        if let Some(record) = self.layer_mut(layer) {
            record.name = core_layer_name(&label);
            record.before_stretch = true;
            record.mask = Some(MaskRecord::Shared {
                mask,
                inverted: false,
            });
        }
        Some(CoreStretch {
            layer,
            over,
            input,
            mask,
        })
    }
}
