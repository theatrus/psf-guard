//! Where a step applies, as one type for every place a document keeps
//! steps, and the calls that add a step there, list the places it can move
//! to, and move it.
//!
//! A document keeps a step in one of three forms: a step of the inputs,
//! whose band says which inputs ([`InputScope`]); a layer's own step; or an
//! adjustment layer of the stack ([`StepScope`]). [`StepTarget`] covers all
//! three, so PSF Studio's menus, its inspector and its control socket add
//! and move a step with the same calls, and a new step goes to the same
//! place whichever of them asked.

use super::flow::{flow_operations as op, is_tool_step, new_tool_step_index};
use super::input_scope::input_group_members;
use super::palette::channel_label;
use super::place::{input_steps, Row};
use super::{
    adjustment_layer, can_be_own, Document, InputScope, LayerSource, StageKind, StepRecord,
    StepScope, StudioError,
};
use crate::image_steps::Accepts;
use uuid::Uuid;

/// What a step applies to.
///
/// As JSON, for PSF Studio's control socket: `{"input": "red"}`,
/// `{"input_group": "rgb"}`, `"every_input"`, `{"own": "<layer id>"}`, and
/// `{"beneath": "<group id>"}` or `{"beneath": null}`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepTarget {
    /// One input alone.
    Input(String),
    /// The inputs of a group, by the group's band ([`InputScope::Group`]).
    InputGroup(String),
    /// Every input.
    EveryInput,
    /// One layer alone, or for a group of layers what its members make
    /// together.
    Own(Uuid),
    /// The layers beneath the step in this group, or with no group every
    /// layer beneath it in the stack.
    Beneath(Option<Uuid>),
}

impl StepTarget {
    fn of_input(scope: InputScope) -> Self {
        match scope {
            InputScope::Input(input) => Self::Input(input),
            InputScope::Group(band) => Self::InputGroup(band),
            InputScope::Every => Self::EveryInput,
        }
    }

    fn input_scope(&self) -> Option<InputScope> {
        match self {
            Self::Input(input) => Some(InputScope::Input(input.clone())),
            Self::InputGroup(band) => Some(InputScope::Group(band.clone())),
            Self::EveryInput => Some(InputScope::Every),
            Self::Own(_) | Self::Beneath(_) => None,
        }
    }

    fn layer_scope(&self) -> Option<StepScope> {
        match self {
            Self::Own(layer) => Some(StepScope::Own(*layer)),
            Self::Beneath(group) => Some(StepScope::Beneath(*group)),
            Self::Input(_) | Self::InputGroup(_) | Self::EveryInput => None,
        }
    }

    /// The band a step of the inputs has for this target. `None` for every
    /// input, and for a target in the layer stack.
    fn band(&self) -> Option<&str> {
        match self {
            Self::Input(band) | Self::InputGroup(band) => Some(band),
            Self::EveryInput | Self::Own(_) | Self::Beneath(_) => None,
        }
    }
}

/// The row a person is on when a step is added or moved: the input a step
/// of the inputs is listed under, and the layer a new adjustment layer goes
/// above.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InHand {
    /// The input whose rows list the step. A step of a group or of every
    /// input is listed under each input it reaches; this one is selected.
    pub input: Option<String>,
    /// The layer a new layer of the stack goes right above.
    pub layer: Option<Uuid>,
}

impl InHand {
    /// The row of the input `input`.
    pub fn input(input: &str) -> Self {
        Self {
            input: Some(input.to_string()),
            layer: None,
        }
    }

    /// The row of the layer `layer`, or of no layer.
    pub fn layer(layer: Option<Uuid>) -> Self {
        Self { input: None, layer }
    }
}

/// One place a step can apply, as a person is offered it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetChoice {
    pub target: StepTarget,
    /// What the choice covers, such as "Ha only" or "Everything beneath".
    pub label: String,
    /// Whether the step applies there now.
    pub on: bool,
}

impl Document {
    /// What `step` applies to now. `None` for a step that is gone, and for
    /// a step of the Sources, Finish or Export stage, which has no choice.
    pub fn step_target(&self, step: Uuid) -> Option<StepTarget> {
        if let Some(scope) = self.step_scope(step) {
            return Some(match scope {
                StepScope::Own(layer) => StepTarget::Own(layer),
                StepScope::Beneath(group) => StepTarget::Beneath(group),
            });
        }
        self.input_step_scope(step).map(StepTarget::of_input)
    }

    /// The places `step` can apply, in the order a person is offered them,
    /// each with its label. `input` is the input a step of the inputs is
    /// listed under. Empty when the step has no choice to make.
    ///
    /// A step of the inputs: the input alone, its group, every input, as
    /// [`Self::input_scopes`] allows. A step in the layer stack: one layer
    /// alone, all of its group, the layers beneath it in its group, or
    /// everything beneath it; a step a layer cannot have as its own
    /// ([`can_be_own`]) is offered the last two.
    pub fn step_targets(&self, step: Uuid, input: Option<&str>) -> Vec<TargetChoice> {
        let Some(now) = self.step_target(step) else {
            return Vec::new();
        };
        let targets: Vec<StepTarget> = match (&now, input) {
            (StepTarget::Own(_) | StepTarget::Beneath(_), _) => self.layer_targets(step),
            (_, Some(input)) => self
                .input_scopes(step, input)
                .into_iter()
                .map(StepTarget::of_input)
                .collect(),
            (_, None) => Vec::new(),
        };
        if targets.len() < 2 && targets.iter().all(|target| *target == now) {
            return Vec::new();
        }
        let together = self.step(step).is_some_and(|(_, step)| is_tool_step(step));
        targets
            .into_iter()
            .map(|target| TargetChoice {
                label: self.target_label(&target, together),
                on: target == now,
                target,
            })
            .collect()
    }

    /// The places in the layer stack the step `step` can apply.
    fn layer_targets(&self, step: Uuid) -> Vec<StepTarget> {
        let (Some(scope), Some((_, record))) = (self.step_scope(step), self.step(step)) else {
            return Vec::new();
        };
        let own_ok = can_be_own(record);
        let layer = |id: Uuid| self.layers().iter().find(|layer| layer.id == id);
        // The layer it would change alone, and the group it is in.
        let (alone, group) = match scope {
            StepScope::Own(owner) => match layer(owner) {
                Some(owner) if owner.source == LayerSource::Group => (None, Some(owner.id)),
                Some(owner) => (Some(owner.id), owner.group),
                None => return Vec::new(),
            },
            StepScope::Beneath(group) => {
                let layers = self.layers();
                let holder = layers.iter().position(|layer| {
                    layer
                        .source
                        .adjustment_step()
                        .is_some_and(|own| own.id == step)
                });
                // The first layer beneath it that is not an adjustment,
                // when it is in the same group.
                let alone = holder.and_then(|at| {
                    layers[..at]
                        .iter()
                        .rev()
                        .find(|other| !other.source.is_adjustment())
                        .filter(|beneath| beneath.group == group)
                        .map(|beneath| beneath.id)
                });
                (alone, group)
            }
        };
        let mut targets = Vec::new();
        if let Some(alone) = alone.filter(|_| own_ok) {
            targets.push(StepTarget::Own(alone));
        }
        if let Some(group) = group {
            if own_ok {
                targets.push(StepTarget::Own(group));
            }
            targets.push(StepTarget::Beneath(Some(group)));
        }
        targets.push(StepTarget::Beneath(None));
        targets.dedup();
        targets
    }

    /// What `target` covers, as a button reads. `together` is for a tool,
    /// which runs on a group of inputs combined into one color image.
    pub fn target_label(&self, target: &StepTarget, together: bool) -> String {
        let name = |id: &Uuid| {
            self.layers()
                .iter()
                .find(|layer| layer.id == *id)
                .map(|layer| (layer.name.clone(), layer.source == LayerSource::Group))
                .unwrap_or_default()
        };
        match target {
            StepTarget::Input(input) => format!("{} only", channel_label(input)),
            StepTarget::InputGroup(band) => {
                // In the group's own order: R, G, B.
                let channels = self.channels();
                let present = input_group_members(band)
                    .unwrap_or_default()
                    .iter()
                    .filter(|member| channels.contains(member))
                    .map(|member| channel_label(member))
                    .collect::<Vec<_>>()
                    .join(", ");
                if together {
                    format!("{present} together")
                } else {
                    format!("All of {present}")
                }
            }
            StepTarget::EveryInput => "Every input".to_string(),
            StepTarget::Own(layer) => match name(layer) {
                (name, true) => format!("All of {name}"),
                (name, false) => format!("{name} only"),
            },
            StepTarget::Beneath(Some(group)) => format!("Beneath it in {}", name(group).0),
            StepTarget::Beneath(None) => "Everything beneath".to_string(),
        }
    }

    /// Moves `step` to apply to `target`, one of [`Self::step_targets`].
    /// The step keeps its id, settings and mask. Returns the row that
    /// shows the step where it now is: under `input` for a step of the
    /// inputs, its layer's own step, or the adjustment layer that holds it.
    pub fn set_step_target(
        &mut self,
        step: Uuid,
        input: Option<&str>,
        target: &StepTarget,
    ) -> Result<Row, StudioError> {
        if let Some(scope) = target.layer_scope() {
            let at = self.set_step_scope(step, scope)?;
            return Ok(match scope {
                StepScope::Own(layer) => Row::LayerStep { layer, step },
                StepScope::Beneath(_) => Row::Layer(at),
            });
        }
        let (Some(scope), Some(input)) = (target.input_scope(), input) else {
            return Err(StudioError::Document(
                "a step of the inputs moves among the inputs it is listed under".to_string(),
            ));
        };
        self.set_input_step_scope(step, input, scope)?;
        Ok(Row::InputStep {
            channel: input.to_string(),
            step,
        })
    }

    /// Adds `step` so that it applies to `target`, where a new step of its
    /// kind goes, and returns the row that shows it.
    ///
    /// Among the inputs, the step takes the target's band and goes:
    ///
    /// - a tool, where a new tool of its kind goes among the band's Linear
    ///   steps ([`new_tool_step_index`]);
    /// - a deconvolution, before the first tool or background extraction,
    ///   so it runs on the stack as it came;
    /// - any other step that works on linear samples, at the end of the
    ///   Linear stage;
    /// - a stretch, a Star stretch or an adjustment, after every
    ///   Stretch-stage step of the inputs it reaches, so each of them lists
    ///   it last.
    ///
    /// In the layer stack, [`StepTarget::Own`] makes it that layer's own
    /// step. [`StepTarget::Beneath`] makes it an adjustment layer right
    /// above the layer in `hand`, in that layer's group, or on top of
    /// every layer when no layer is in hand.
    pub fn add_step(
        &mut self,
        target: &StepTarget,
        step: StepRecord,
        hand: &InHand,
    ) -> Result<Row, StudioError> {
        let id = step.id;
        match target {
            StepTarget::Own(layer) => {
                self.insert_layer_step(*layer, step)?;
                Ok(Row::LayerStep {
                    layer: *layer,
                    step: id,
                })
            }
            StepTarget::Beneath(_) => Ok(Row::Layer(match hand.layer {
                Some(layer) => {
                    let adjustment = adjustment_layer(step);
                    let holder = adjustment.id;
                    self.insert_layer_above(Some(layer), adjustment)?;
                    holder
                }
                None => self.add_picture_step(step),
            })),
            StepTarget::Input(_) | StepTarget::InputGroup(_) | StepTarget::EveryInput => {
                let band = target.band();
                let mut step = step;
                step.band = band.map(str::to_string);
                let (stage, at) = self.new_input_step_place(band, &step);
                self.insert_step(stage, at, step)?;
                // The input whose rows show it: the one in hand, or the
                // first the step reaches.
                let listed = hand
                    .input
                    .clone()
                    .or_else(|| self.inputs_reached(band).into_iter().next())
                    .unwrap_or_default();
                Ok(Row::InputStep {
                    channel: listed,
                    step: id,
                })
            }
        }
    }

    /// The target among the inputs that a step with `band` has: one input,
    /// a group of inputs, or with no band every input.
    pub fn input_target(&self, band: Option<&str>) -> StepTarget {
        match band {
            None => StepTarget::EveryInput,
            Some(band) if super::is_input_group(band) => StepTarget::InputGroup(band.to_string()),
            Some(band) => StepTarget::Input(band.to_string()),
        }
    }

    /// The inputs a step with `band` reaches: the input, a group's inputs
    /// the picture has, or every input.
    fn inputs_reached(&self, band: Option<&str>) -> Vec<String> {
        let channels = self.channels();
        match band {
            None => channels,
            Some(band) => match input_group_members(band) {
                Some(members) => members
                    .into_iter()
                    .filter(|member| channels.contains(member))
                    .collect(),
                None => vec![band.to_string()],
            },
        }
    }

    /// The stage and the index a new step of the inputs with `band` goes
    /// to: see [`Self::add_step`].
    fn new_input_step_place(&self, band: Option<&str>, step: &StepRecord) -> (StageKind, usize) {
        let name = step.kind.name();
        if is_tool_step(step) {
            let at = new_tool_step_index(self, band.unwrap_or_default(), name);
            return (StageKind::Linear, at);
        }
        let linear = &self.stage(StageKind::Linear).steps;
        if name == op::DECONVOLUTION {
            let at = linear
                .iter()
                .position(|other| is_tool_step(other) || other.kind.name() == op::BACKGROUND)
                .unwrap_or(linear.len());
            return (StageKind::Linear, at);
        }
        let after_stretch = step.kind.accepts() == Accepts::Display
            || [op::STRETCH, op::STAR_STRETCH].contains(&name);
        if !after_stretch {
            return (StageKind::Linear, linear.len());
        }
        let steps = &self.stage(StageKind::Stretch).steps;
        let listed: Vec<Uuid> = self
            .inputs_reached(band)
            .iter()
            .flat_map(|input| input_steps(self, input))
            .map(|listed| listed.id)
            .collect();
        let at = steps
            .iter()
            .rposition(|other| listed.contains(&other.id))
            .map_or(steps.len(), |at| at + 1);
        (StageKind::Stretch, at)
    }
}
