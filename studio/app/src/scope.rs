//! What an adjustment or a tool applies to, as one list of choices for the
//! inspector's **Applies to** and the step menu.
//!
//! A step in the layer stack applies to one layer, all of a group, the
//! layers beneath it in its group, or everything beneath it
//! ([`StepScope`]). A step of the inputs applies to one input, the inputs of
//! its group, or every input ([`InputScope`]). Both lists read the same way
//! and are chosen the same way, wherever the step is.

use super::Studio;
use crate::studio_model::{
    can_be_own, channel_label, flow_operations, input_group_members, is_tool_step, InputScope,
    LayerSource, Row, StepScope,
};
use uuid::Uuid;

/// A place a step can be moved to.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ScopeChoice {
    /// A place in the layer stack.
    Layer(StepScope),
    /// A scope among the inputs, for the step as listed under `channel`.
    Input { channel: String, scope: InputScope },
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

impl Studio {
    /// Where `step` can apply. `channel` is the input it is listed under,
    /// for a step of the inputs; `None` for a step in the layer stack.
    /// `None` when there is no choice to make.
    pub(super) fn scope_choices(&self, step: Uuid, channel: Option<&str>) -> Option<Choices> {
        match channel {
            Some(channel) => self.input_scope_choices(step, channel),
            None => self.layer_scope_choices(step),
        }
    }

    /// Moves `step` to `scope` and keeps it selected where it now is.
    pub(super) fn choose_scope(&mut self, step: Uuid, scope: &ScopeChoice) {
        match scope {
            ScopeChoice::Layer(choice) => {
                let Ok(at) = self.document.set_step_scope(step, *choice) else {
                    return;
                };
                self.selected = match choice {
                    StepScope::Own(layer) => Row::LayerStep {
                        layer: *layer,
                        step,
                    },
                    StepScope::Beneath(_) => Row::Layer(at),
                };
            }
            ScopeChoice::Input { channel, scope } => {
                // The step stays listed under the same input.
                let _ = self
                    .document
                    .set_input_step_scope(step, channel, scope.clone());
            }
        }
    }

    /// One layer alone, all of its group, the layers beneath it in its
    /// group, or every layer beneath it in the stack. A step that reads the
    /// whole picture beneath it, such as Tone, is offered only the places
    /// in the stack.
    fn layer_scope_choices(&self, step: Uuid) -> Option<Choices> {
        let scope = self.document.step_scope(step)?;
        let (_, record) = self.document.step(step)?;
        let own_ok = can_be_own(record);
        // The layer it would change alone, and the group it is in.
        let (alone, group) = match scope {
            StepScope::Own(owner) => {
                let owner = self.layer(owner)?;
                if owner.source == LayerSource::Group {
                    (None, Some(owner.id))
                } else {
                    (Some(owner.id), owner.group)
                }
            }
            StepScope::Beneath(group) => {
                let holder = self.document.layers().iter().find(|layer| {
                    layer
                        .source
                        .adjustment_step()
                        .is_some_and(|own| own.id == step)
                })?;
                let alone = self.layer_beneath(holder.id).filter(|beneath| {
                    self.layer(*beneath)
                        .is_some_and(|layer| layer.group == group)
                });
                (alone, group)
            }
        };
        let name = |id: Uuid| {
            self.layer(id)
                .map_or_else(String::new, |layer| layer.name.clone())
        };
        let mut choices: Vec<(String, &'static str, StepScope)> = Vec::new();
        if let Some(alone) = alone.filter(|_| own_ok) {
            // A group's own step changes all of the group.
            let label = match self.layer(alone) {
                Some(layer) if layer.source == LayerSource::Group => {
                    format!("All of {}", layer.name)
                }
                _ => format!("{} only", name(alone)),
            };
            choices.push((label, "scope-own", StepScope::Own(alone)));
        }
        if let Some(group) = group {
            if own_ok {
                choices.push((
                    format!("All of {}", name(group)),
                    "scope-group",
                    StepScope::Own(group),
                ));
            }
            choices.push((
                format!("Beneath it in {}", name(group)),
                "scope-in-group",
                StepScope::Beneath(Some(group)),
            ));
        }
        choices.push((
            "Everything beneath".to_string(),
            "scope-stack",
            StepScope::Beneath(None),
        ));
        if choices.len() < 2 && choices.iter().all(|(_, _, choice)| *choice == scope) {
            return None;
        }
        Some(Choices {
            choices: choices
                .into_iter()
                .map(|(label, id, choice)| Choice {
                    label,
                    id,
                    on: choice == scope,
                    scope: ScopeChoice::Layer(choice),
                })
                .collect(),
            help: "One layer alone; all of a group, its members blended together; the layers beneath it in its group; or every layer beneath it in the stack. Dragging an adjustment layer onto a layer, or between layers, does the same.",
        })
    }

    /// `channel` alone, the inputs of its group, or every input of stacks,
    /// as the document allows for the step.
    fn input_scope_choices(&self, step: Uuid, channel: &str) -> Option<Choices> {
        let scopes = self.document.input_scopes(step, channel);
        if scopes.len() < 2 {
            return None;
        }
        let scope = self.document.input_step_scope(step)?;
        let (_, record) = self.document.step(step)?;
        let tool = is_tool_step(record);
        let channels = self.document.channels();
        // In the group's own order: R, G, B.
        let present = |band: &str| -> String {
            input_group_members(band)
                .unwrap_or_default()
                .iter()
                .filter(|member| channels.contains(member))
                .map(|channel| channel_label(channel))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let choices = scopes
            .into_iter()
            .map(|choice| {
                let (label, id) = match &choice {
                    InputScope::Input(input) => {
                        (format!("{} only", channel_label(input)), "input-scope-own")
                    }
                    InputScope::Group(band) if tool => {
                        (format!("{} together", present(band)), "input-scope-group")
                    }
                    InputScope::Group(band) => {
                        (format!("All of {}", present(band)), "input-scope-group")
                    }
                    InputScope::Every => ("Every input".to_string(), "input-scope-every"),
                };
                Choice {
                    label,
                    id,
                    on: choice == scope,
                    scope: ScopeChoice::Input {
                        channel: channel.to_string(),
                        scope: choice,
                    },
                }
            })
            .collect();
        let help = if tool {
            "One input alone, or the inputs of its color group combined into one color image, as the tool sees them. The tool runs again when the picture is next prepared."
        } else if record.kind.name() == flow_operations::DECONVOLUTION {
            "One input alone, or each input of its color group with the same settings. The picture needs preparing again."
        } else {
            "One input alone; each input of its group; or every input of stacks. It changes each of them after its stretch, wherever a layer shows it."
        };
        Some(Choices { choices, help })
    }
}
