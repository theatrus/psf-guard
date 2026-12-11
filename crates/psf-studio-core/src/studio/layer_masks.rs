//! The masks that limit single layers, as a list a person can look through.
//!
//! A layer or a group applies where its own mask lets it: strokes painted
//! by hand, a mask shared with other layers, or a range of brightness. A
//! clipped layer applies, besides, only inside the mask of the layer it is
//! clipped to. [`layer_masks`] lists every layer that is limited in one of
//! these ways, with what its mask is made of, so the tree can show the
//! masks in one place and a pane can draw one in gray.
//!
//! Nothing here knows of a toolkit or a GPU.

use super::{Document, LayerRecord, MaskRecord};
use uuid::Uuid;

/// What a mask of a layer's own is made of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaskParts {
    /// How many gradients its painted mask has.
    pub gradients: usize,
    /// Strokes painted by hand: how many, and the blur their edges have,
    /// in document pixels.
    pub painted: Option<(usize, f32)>,
    /// A mask shared with other layers: its name, and whether the layer
    /// shows where the mask is weak.
    pub shared: Option<(String, bool)>,
    /// Whether the layer is limited to a range of brightness.
    pub range: bool,
}

impl MaskParts {
    fn of(document: &Document, layer: &LayerRecord) -> Self {
        let strokes = |mask: &super::PaintedMask| (mask.strokes.len(), mask.blur);
        let gradients = |mask: &super::PaintedMask| mask.gradients.len();
        let mut parts = Self::default();
        match &layer.mask {
            Some(MaskRecord::Painted(mask)) => {
                parts.painted = Some(strokes(mask));
                parts.gradients = gradients(mask);
            }
            Some(MaskRecord::Range { .. }) => parts.range = true,
            Some(MaskRecord::Shared { mask, inverted }) => {
                parts.shared = Some((
                    document
                        .mask(*mask)
                        .map_or("a mask that is gone", |mask| mask.name.as_str())
                        .to_string(),
                    *inverted,
                ));
                parts.painted = layer.painted_too.as_ref().map(strokes);
                parts.gradients = layer.painted_too.as_ref().map_or(0, gradients);
            }
            None => {}
        }
        parts
    }

    /// Whether the layer has no mask of its own.
    pub fn is_empty(&self) -> bool {
        self.painted.is_none() && self.shared.is_none() && !self.range
    }

    /// The parts in a few words each, such as "3 strokes painted, blur 4
    /// px". Empty for no mask.
    pub fn words(&self) -> Vec<String> {
        let mut words = Vec::new();
        if let Some((name, inverted)) = &self.shared {
            words.push(if *inverted {
                format!("the inverse of {name}")
            } else {
                format!("the shared mask {name}")
            });
        }
        if self.gradients > 0 {
            words.push(super::row_text::counted(self.gradients, "gradient"));
        }
        if let Some((strokes, blur)) = self.painted.filter(|(strokes, _)| *strokes > 0) {
            let painted = match strokes {
                1 => "1 stroke painted".to_string(),
                strokes => format!("{strokes} strokes painted"),
            };
            words.push(if blur > 0.0 {
                format!("{painted}, blur {blur:.0} px")
            } else {
                painted
            });
        }
        if self.range {
            words.push("a range of brightness".to_string());
        }
        words
    }
}

/// The layer a clipped layer is clipped to, and that layer's mask.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPart {
    /// The layer clipped to.
    pub base: Uuid,
    pub base_name: String,
    /// That layer's own mask. A range of brightness is not part of what a
    /// clipped layer takes from it.
    pub parts: MaskParts,
    /// Whether that layer is hidden: a layer clipped to a hidden layer
    /// does not show at all.
    pub hidden: bool,
}

/// One layer's mask: what limits where the layer applies.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerMask {
    /// The layer limited.
    pub layer: Uuid,
    pub layer_name: String,
    /// The layer's own mask.
    pub own: MaskParts,
    /// The mask it is clipped by, for a clipped layer.
    pub clip: Option<ClipPart>,
}

impl LayerMask {
    /// The mask of `layer`, or `None` for a layer that is limited by
    /// nothing: no mask of its own, and not clipped.
    pub fn of(document: &Document, layer: Uuid) -> Option<Self> {
        let record = document.layers().iter().find(|other| other.id == layer)?;
        let own = MaskParts::of(document, record);
        // An adjustment has no pixels to clip.
        let clip = (record.clipped && !record.source.is_adjustment())
            .then(|| clip_base(document, layer))
            .flatten()
            .map(|base| ClipPart {
                base: base.id,
                base_name: base.name.clone(),
                parts: MaskParts {
                    range: false,
                    ..MaskParts::of(document, base)
                },
                hidden: !base.visible,
            });
        (!own.is_empty() || clip.is_some()).then(|| Self {
            layer,
            layer_name: record.name.clone(),
            own,
            clip,
        })
    }

    /// The row's name: whose mask it is, and for a clipped layer whose
    /// mask it is clipped by.
    pub fn title(&self) -> String {
        match (&self.clip, self.own.is_empty()) {
            (None, _) => format!("{}'s mask", self.layer_name),
            (Some(clip), true) => {
                format!("{}, clipped to {}", self.layer_name, clip.base_name)
            }
            (Some(clip), false) => {
                format!("{}'s mask, clipped to {}", self.layer_name, clip.base_name)
            }
        }
    }

    /// What the mask is made of, as phrases: the layer's own parts, then
    /// what the clip adds.
    pub fn made_of(&self) -> Vec<String> {
        let mut words = self.own.words();
        if let Some(clip) = &self.clip {
            words.push(if clip.hidden {
                format!(
                    "{} is hidden, so {} does not show",
                    clip.base_name, self.layer_name
                )
            } else if clip.parts.is_empty() && self.own.is_empty() {
                format!(
                    "{} has no mask, so the clip lets {} apply everywhere",
                    clip.base_name, self.layer_name
                )
            } else if clip.parts.is_empty() {
                // The layer's own mask still limits it.
                format!(
                    "{} has no mask, so the clip limits {} no further",
                    clip.base_name, self.layer_name
                )
            } else {
                format!(
                    "inside {}'s mask ({})",
                    clip.base_name,
                    clip.parts.words().join(", ")
                )
            });
        }
        words
    }

    /// Why the gray picture of this mask is one flat value, for a pane's
    /// label. `None` for a mask that varies: its label has no legend.
    pub fn legend(&self) -> Option<String> {
        match &self.clip {
            Some(clip) if clip.hidden => Some(format!(
                "{} is hidden, so {} does not show",
                clip.base_name, self.layer_name
            )),
            Some(clip) if clip.parts.is_empty() && self.own.is_empty() => Some(format!(
                "{} has no mask, so {} applies everywhere",
                clip.base_name, self.layer_name
            )),
            _ => None,
        }
    }
}

/// The layer a clipped layer or group is clipped to: the nearest layer
/// beneath it, or beneath a group's members, in the same group, that is
/// not clipped and is not an adjustment.
pub fn clip_base(document: &Document, id: Uuid) -> Option<&LayerRecord> {
    let layers = document.layers();
    let low = *document.block_of(id)?.start();
    let group = layers.iter().find(|layer| layer.id == id)?.group;
    layers[..low]
        .iter()
        .rev()
        .filter(|other| other.group == group)
        .find(|other| !other.clipped && !other.source.is_adjustment())
}

/// The layers and groups clipped to the layer or group `id`: they show
/// only inside its mask.
pub fn layers_clipped_to(document: &Document, id: Uuid) -> impl Iterator<Item = &LayerRecord> {
    document.layers().iter().filter(move |layer| {
        layer.clipped && clip_base(document, layer.id).is_some_and(|base| base.id == id)
    })
}

/// Every layer and group that a mask limits, top of the stack first, as
/// the tree lists layers.
pub fn layer_masks(document: &Document) -> Vec<LayerMask> {
    document
        .layers()
        .iter()
        .rev()
        .filter_map(|layer| LayerMask::of(document, layer.id))
        .collect()
}
