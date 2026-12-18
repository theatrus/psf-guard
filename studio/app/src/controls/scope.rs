//! What an adjustment or a tool applies to, as one list of choices for the
//! inspector's **Applies to** and the step menu, and the one call that adds
//! a step wherever it is to apply.
//!
//! The document decides both ([`StepTarget`]): a step of the inputs applies
//! to one input, the inputs of its group, or every input; a step in the
//! layer stack to one layer, all of a group, the layers beneath it in its
//! group, or everything beneath it. Both lists read the same way and are
//! chosen the same way, wherever the step is.

use super::Studio;
use crate::studio_model::{flow_operations, is_tool_step, InHand, StepRecord, StepTarget};
use uuid::Uuid;

/// A place a step can be moved to: the target, and the input a step of the
/// inputs is listed under.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ScopeChoice {
    pub input: Option<String>,
    pub target: StepTarget,
}

/// One choice of where a step applies.
pub(super) struct Choice {
    /// What the choice covers, as a button reads.
    pub label: String,
    /// The button's element id.
    pub id: &'static str,
    /// Whether the step applies there now.
    pub on: bool,
    pub scope: ScopeChoice,
}

/// The choices for one step, and what they mean.
pub(super) struct Choices {
    pub choices: Vec<Choice>,
    pub help: &'static str,
}

/// The element id of the button for `target`. A group of layers' own step
/// is "all of the group", as [`StepTarget::InputGroup`] is among inputs.
fn choice_id(target: &StepTarget, group: bool) -> &'static str {
    match target {
        StepTarget::Input(_) => "input-scope-own",
        StepTarget::InputGroup(_) => "input-scope-group",
        StepTarget::EveryInput => "input-scope-every",
        StepTarget::Own(_) if group => "scope-group",
        StepTarget::Own(_) => "scope-own",
        StepTarget::Beneath(Some(_)) => "scope-in-group",
        StepTarget::Beneath(None) => "scope-stack",
    }
}

impl Studio {
    /// Where `step` can apply. `channel` is the input it is listed under,
    /// for a step of the inputs; `None` for a step in the layer stack.
    /// `None` when there is no choice to make.
    pub(super) fn scope_choices(&self, step: Uuid, channel: Option<&str>) -> Option<Choices> {
        let targets = self.document.step_targets(step, channel);
        if targets.is_empty() {
            return None;
        }
        let (_, record) = self.document.step(step)?;
        let tool = is_tool_step(record);
        let among_inputs = targets.iter().any(|choice| {
            matches!(
                choice.target,
                StepTarget::Input(_) | StepTarget::InputGroup(_) | StepTarget::EveryInput
            )
        });
        let help: &'static str = if !among_inputs {
            HELP_LAYER
        } else if tool {
            HELP_INPUT_TOOL
        } else if record.kind.name() == flow_operations::DECONVOLUTION {
            HELP_INPUT_DECONVOLUTION
        } else {
            HELP_INPUT
        };
        let is_group = |target: &StepTarget| match target {
            StepTarget::Own(layer) => self
                .layer(*layer)
                .is_some_and(|layer| layer.source == crate::studio_model::LayerSource::Group),
            _ => false,
        };
        let choices = targets
            .into_iter()
            .map(|choice| Choice {
                id: choice_id(&choice.target, is_group(&choice.target)),
                label: choice.label,
                on: choice.on,
                scope: ScopeChoice {
                    input: channel.map(str::to_string),
                    target: choice.target,
                },
            })
            .collect();
        Some(Choices { choices, help })
    }

    /// Moves `step` to `scope` and keeps it selected where it now is.
    pub(super) fn choose_scope(&mut self, step: Uuid, scope: &ScopeChoice) {
        if let Ok(row) = self
            .document
            .set_step_target(step, scope.input.as_deref(), &scope.target)
        {
            self.selected = row;
        }
    }

    /// Adds `step` so that it applies to `target`, where the document puts
    /// a new step of its kind, and selects it. `hand` is the row it was
    /// added from.
    pub(super) fn add_step_to(&mut self, target: StepTarget, step: StepRecord, hand: InHand) {
        let id = step.id;
        let step = Self::start_measured(step);
        if let Ok(row) = self.document.add_step(&target, step, &hand) {
            self.selected = row.clone();
            self.measure_added(id, row);
        }
    }

    /// Adds `step` to the layer `layer`'s own steps, where a new step of
    /// its kind goes, and selects it.
    pub(super) fn add_layer_step(&mut self, layer: Uuid, step: StepRecord) {
        self.add_step_to(StepTarget::Own(layer), step, InHand::layer(Some(layer)));
    }
}

const HELP_LAYER: &str = "One layer alone; all of a group, its members blended together; the layers beneath it in its group; or every layer beneath it in the stack. Dragging an adjustment layer onto a layer, or between layers, does the same.";
const HELP_INPUT_TOOL: &str = "One input alone, or the inputs of its color group combined into one color image, as the tool sees them. The tool runs again when the picture is next prepared.";
const HELP_INPUT_DECONVOLUTION: &str = "One input alone, or each input of its color group with the same settings. The picture needs preparing again.";
const HELP_INPUT: &str = "One input alone; each input of its group; or every input of stacks. It changes each of them after its stretch, wherever a layer shows it.";
