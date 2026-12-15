//! What a row of the tree says: its name, and the words under it.
//!
//! PSF Studio's tree and PSF Guard's web page for a picture list the same
//! rows ([`super::tree_rows`]) and say the same thing on each. What a row
//! says of the document alone is here. PSF Studio adds what only it knows,
//! such as a step its canvas does not draw yet.

use super::controls::{RANGE_BRIGHTEST, STRETCHES};
use super::flow::is_tool_step;
use super::input_scope::input_group_members;
#[cfg(test)]
use super::palette::stack_label;
use super::place::{input_steps, nesting_group, Row};
use super::InputName;
use super::{layer_masks, Document, LayerRecord, LayerSource, MaskRecord, StepRecord};
use uuid::Uuid;

/// `count` of a thing: "1 step", "3 steps".
pub fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// Where a mask limits its layer or step, in a few words.
pub fn mask_words(document: &Document, mask: &Option<MaskRecord>) -> Option<String> {
    match mask {
        Some(MaskRecord::Painted(mask)) => Some(match (mask.gradients.len(), mask.strokes.len()) {
            (0, strokes) => format!("painted mask, {}", counted(strokes, "stroke")),
            (gradients, 0) => format!("painted mask, {}", counted(gradients, "gradient")),
            (gradients, strokes) => format!(
                "painted mask, {} and {}",
                counted(gradients, "gradient"),
                counted(strokes, "stroke")
            ),
        }),
        Some(MaskRecord::Range { low, high, .. }) => Some(if *high >= RANGE_BRIGHTEST {
            format!("brightness above {low:.2}")
        } else {
            format!("brightness {low:.2} to {high:.2}")
        }),
        Some(MaskRecord::Shared { mask, inverted }) => {
            let name = document
                .mask(*mask)
                .map_or("a mask that is gone", |mask| mask.name.as_str());
            Some(if *inverted {
                format!("where {name} is weak")
            } else {
                format!("where {name} is strong")
            })
        }
        None => None,
    }
}

/// What the bottom row of an input's group says under its name.
pub fn stack_words(document: &Document, channel: &str) -> String {
    if let Some(input) = channel.taken_out_of() {
        format!(
            "as the star removal took them out of {}",
            document.input_label(input)
        )
    } else if let Some(input) = channel.line_of() {
        format!(
            "{} with its continuum subtracted, before any step",
            document.input_label(input)
        )
    } else if channel.is_sum() {
        match super::sum_inputs(channel, &document.channels()) {
            Some(inputs) => format!(
                "{} added together, before any step",
                inputs
                    .iter()
                    .map(|input| document.input_label(input))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            None => "its stacks added together, before any step".to_string(),
        }
    } else {
        "as stacked, before any step".to_string()
    }
}

/// The inputs a group's step applies to, such as "Red, Green, Blue
/// together" for a color group's tool, which runs on them combined, or "R
/// stars, G stars, B stars" for an adjustment of each, or "R, G, B combined
/// in RGB" for an adjustment set to work on them combined
/// ([`StepRecord::combined`]). `None` for a step of one input or of every
/// input.
pub fn group_applies_to(document: &Document, step: &StepRecord) -> Option<String> {
    let band = step.band.as_deref()?;
    // In the group's own order: R, G, B.
    let channels = document.channels();
    let present: Vec<String> = input_group_members(band)?
        .iter()
        .filter(|member| channels.contains(member))
        .map(|member| document.input_label(member))
        .collect();
    Some(if is_tool_step(step) {
        format!("{} together", present.join(", "))
    } else if step.combined {
        // Combined in the group of layers that shows them all, when the
        // picture has one.
        let layers = document.layers().iter().find(|layer| {
            layer.source == super::LayerSource::Group
                && document.inputs_shown_together(layer.id).as_deref() == Some(band)
        });
        match layers {
            Some(layers) => format!("{} combined in {}", present.join(", "), layers.name),
            None => format!("{} combined", present.join(", ")),
        }
    } else {
        present.join(", ")
    })
}

/// What a step of an input applies to: the inputs of its color group,
/// every input, or this input only. A Stretch step says first which
/// stretch it is, so two of them are told apart.
pub fn input_step_applies_to(document: &Document, channel: &str, step: &StepRecord) -> String {
    let shared = input_steps(document, channel)
        .iter()
        .any(|listed| listed.id == step.id && listed.shared);
    let applies_to = if let Some(group) = group_applies_to(document, step) {
        group
    } else if shared {
        "every input".to_string()
    } else {
        format!("{} only", document.input_label(channel))
    };
    let stretch = match &step.kind {
        super::StepKind::Operation { settings, .. } => settings["model"]["type"]
            .as_str()
            .and_then(|kind| STRETCHES.iter().find(|(name, _)| *name == kind))
            .map(|(_, label)| *label),
        super::StepKind::Heal { .. } => None,
    };
    match stretch {
        Some(stretch) => format!("{stretch} · {applies_to}"),
        None => applies_to,
    }
}

/// The layer a clipped layer is clipped to: the nearest layer beneath it in
/// its group that shows pixels and is not itself clipped.
pub fn clipped_to(document: &Document, id: Uuid) -> Option<&LayerRecord> {
    let layers = document.layers();
    let index = layers.iter().position(|layer| layer.id == id)?;
    let layer = layers.get(index).filter(|layer| layer.clipped)?;
    layers[..index]
        .iter()
        .rev()
        .filter(|other| other.group == layer.group)
        .find(|other| !other.clipped && !other.source.is_adjustment())
}

/// What a layer's row says under its name: a group's size, how the layer
/// blends or what an adjustment changes, what it is clipped to, and its
/// mask.
pub fn layer_words(document: &Document, layer: &LayerRecord) -> String {
    let is_adjustment = layer.source.is_adjustment();
    let mut words = Vec::new();
    if layer.source == LayerSource::Group {
        words.push(format!(
            "group of {}",
            counted(document.group_members(layer.id).count(), "layer")
        ));
    }
    words.push(if is_adjustment && layer.group.is_some() {
        "every member beneath".to_string()
    } else if is_adjustment {
        "every layer beneath".to_string()
    } else {
        format!("{} · {:.0}%", layer.blend, layer.opacity * 100.0)
    });
    if let Some(base) = clipped_to(document, layer.id) {
        words.push(format!("clipped to {}", base.name));
    }
    if document.second_stretch(layer.id).is_some() {
        words.push("before the input's stretch".to_string());
    }
    words.extend(mask_words(document, &layer.mask));
    words.join(" · ")
}

/// What a step's row says under its name: what it applies to, then its
/// mask.
fn step_words(document: &Document, step: &StepRecord, applies_to: String) -> String {
    let mut words = vec![applies_to];
    words.extend(mask_words(document, &step.mask));
    words.join(" · ")
}

impl Row {
    /// The row's name, as the tree shows it. `None` for a row whose layer,
    /// step or mask the document no longer has.
    pub fn name(&self, document: &Document) -> Option<String> {
        let layer = |id: &Uuid| document.layers().iter().find(|layer| layer.id == *id);
        let step = |id: &Uuid| document.step(*id).map(|(_, step)| step);
        Some(match self {
            Row::Final => "Final picture".to_string(),
            Row::Combined => "Combined".to_string(),
            Row::InputStep { step: id, .. } | Row::LayerStep { step: id, .. } => {
                step(id)?.kind.name().to_string()
            }
            Row::Layer(id) => layer(id)?.name.clone(),
            Row::Mask(id) => document.mask(*id)?.name.clone(),
            Row::LayerMask(id) => layer_masks(document)
                .into_iter()
                .find(|mask| mask.layer == *id)?
                .title(),
            Row::Input(channel) => document.input_label(channel),
            Row::InputGroup { first, .. } => nesting_group(document, first)?
                .1
                .iter()
                .map(|member| document.input_label(member))
                .collect::<Vec<_>>()
                .join(", "),
            Row::InputStack(channel) => document.input_stack_label(channel),
        })
    }

    /// The words under the row's name: what the row is made of or applies
    /// to, as the document alone says it.
    pub fn words(&self, document: &Document) -> String {
        match self {
            Row::Final => "every step".to_string(),
            Row::Combined => "every layer".to_string(),
            Row::Layer(id) => document
                .layers()
                .iter()
                .find(|layer| layer.id == *id)
                .map(|layer| layer_words(document, layer))
                .unwrap_or_default(),
            Row::LayerStep { layer, step } => {
                let name = document
                    .layers()
                    .iter()
                    .find(|other| other.id == *layer)
                    .map(|layer| layer.name.clone())
                    .unwrap_or_default();
                document
                    .step(*step)
                    .map(|(_, step)| step_words(document, step, format!("{name} only")))
                    .unwrap_or_default()
            }
            Row::Mask(id) => {
                let mut words = vec![format!(
                    "shared by {}",
                    counted(document.layers_using_mask(*id).count(), "layer")
                )];
                if let Some(mask) = document.mask(*id).filter(|mask| !mask.touch_ups.is_empty()) {
                    words.push(counted(mask.touch_ups.len(), "touch-up"));
                }
                words.join(" · ")
            }
            Row::LayerMask(id) => layer_masks(document)
                .into_iter()
                .find(|mask| mask.layer == *id)
                .map(|mask| mask.made_of().join(" · "))
                .unwrap_or_default(),
            Row::Input(channel) => counted(input_steps(document, channel).len(), "step"),
            Row::InputGroup { band, first } => {
                let members =
                    nesting_group(document, first).map_or(0, |(_, members)| members.len());
                // The steps that apply to the group as a whole, which each
                // of its inputs lists.
                let shared = input_steps(document, first)
                    .iter()
                    .filter(|step| {
                        document
                            .step(step.id)
                            .is_some_and(|(_, step)| step.band.as_deref() == Some(band.as_str()))
                    })
                    .count();
                format!(
                    "group of {} · {}",
                    counted(members, "input"),
                    counted(shared, "shared step")
                )
            }
            Row::InputStep { channel, step } => document
                .step(*step)
                .map(|(_, step)| {
                    let applies_to = input_step_applies_to(document, channel, step);
                    step_words(document, step, applies_to)
                })
                .unwrap_or_default(),
            Row::InputStack(channel) => stack_words(document, channel),
        }
    }

    /// How far the row is indented under the row it belongs to: a step
    /// under its picture, layer or input, and a member under each group it
    /// is in.
    pub fn depth(&self, document: &Document) -> usize {
        // An input in a group is indented under the group's row.
        let input_depth = |channel: &str| usize::from(nesting_group(document, channel).is_some());
        match self {
            Row::InputGroup { .. } => 0,
            Row::Input(channel) => input_depth(channel),
            Row::InputStack(channel) => input_depth(channel) + 1,
            Row::InputStep { channel, .. } => input_depth(channel) + 1,
            Row::Layer(id) => document.ancestors(*id).len(),
            Row::LayerStep { layer, .. } => document.ancestors(*layer).len() + 1,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::{document_from_color_setup, tree_rows, TreeFolds};

    fn document() -> Document {
        let settings = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS).unwrap();
        document_from_color_setup("Default", &settings, &["ha", "oiii", "sii"]).unwrap()
    }

    #[test]
    fn every_row_of_the_tree_has_a_name_and_says_what_it_is() {
        let document = document();
        let folds = TreeFolds {
            open_inputs: ["ha".to_string()].into(),
            stars_folded: false,
        };
        let rows = tree_rows(&document, &Row::Final, &folds);
        assert!(rows.len() > 8);
        for listed in &rows {
            let name = listed.row.name(&document);
            assert!(
                name.is_some_and(|name| !name.is_empty()),
                "{:?}",
                listed.row
            );
            assert!(!listed.row.words(&document).is_empty(), "{:?}", listed.row);
        }
        assert_eq!(rows[0].row.name(&document).unwrap(), "Final picture");
        assert_eq!(rows[0].row.words(&document), "every step");
        assert_eq!(Row::Combined.words(&document), "every layer");
        let stack = Row::InputStack("ha".to_string());
        assert_eq!(stack.name(&document).unwrap(), stack_label("ha"));
        assert_eq!(stack.words(&document), "as stacked, before any step");
        // Ha is in the lines' group with OIII and SII: its stack is
        // nested under Ha, under the group.
        assert_eq!(stack.depth(&document), 2);
        let input = Row::Input("ha".to_string());
        assert_eq!(input.name(&document).unwrap(), "Ha");
        assert!(input.words(&document).ends_with("steps"));
        // A row whose layer is gone has no name.
        assert_eq!(Row::Layer(Uuid::nil()).name(&document), None);
    }

    #[test]
    fn a_layer_says_how_it_blends_and_a_stretch_step_which_stretch_it_is() {
        let document = document();
        let layer = &document.layers()[0];
        let words = Row::Layer(layer.id).words(&document);
        assert!(
            words.starts_with(&format!("{} · {:.0}%", layer.blend, layer.opacity * 100.0)),
            "{words}"
        );
        let stretch = input_steps(&document, "ha")
            .into_iter()
            .find(|step| {
                document.step(step.id).unwrap().1.kind.name()
                    == crate::studio::flow_operations::STRETCH
            })
            .unwrap();
        let row = Row::InputStep {
            channel: "ha".to_string(),
            step: stretch.id,
        };
        let words = row.words(&document);
        assert!(
            STRETCHES
                .iter()
                .any(|(_, label)| words.starts_with(&format!("{label} · "))),
            "{words}"
        );
        assert!(
            words.contains("every input") || words.contains("Ha only"),
            "{words}"
        );
    }
}
