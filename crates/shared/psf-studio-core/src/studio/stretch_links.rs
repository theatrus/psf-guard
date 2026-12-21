//! Linked stretches: inputs whose first stretches are resolved together.
//!
//! A first stretch is resolved from its input's own samples: its sky level
//! is that input's sky. Two inputs stretched that way each land their own
//! sky on the same level, whatever one holds that the other does not. In a
//! frame that faint hydrogen fills, hydrogen's glow is taken for sky and
//! comes out as dark as oxygen's empty sky.
//!
//! Linked inputs share one resolution instead. Their samples are measured
//! as one set, so one range and one sky level serve them all, and an input
//! that is brighter everywhere stays brighter. This is the stretch of a
//! color image made from linear channels, without combining them first.
//! The link is kept on each input's first Stretch step
//! ([`StepRecord::linked_inputs`]), and the linked steps keep the same
//! settings: the kind of stretch, its settings, and the sky floor and core
//! compression beside them.

use super::flow::flow_operations as op;
use super::{Document, StageKind, StepKind, StepRecord};
use uuid::Uuid;

impl Document {
    /// The first Stretch step of `input`, on or off.
    fn first_stretch_of(&self, input: &str) -> Option<&StepRecord> {
        self.stage(StageKind::Stretch)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::STRETCH && step.band.as_deref() == Some(input))
    }

    /// The groups of inputs whose first stretches are resolved together,
    /// each in the order of the document's inputs.
    ///
    /// An input is in a group when its first Stretch step is on and lists
    /// the group. A group is the inputs that list the same inputs, and has
    /// two or more of them: an input whose partners are gone, or whose
    /// first stretch is off, is stretched on its own.
    pub fn stretch_links(&self) -> Vec<Vec<String>> {
        let mut groups: Vec<(Vec<String>, Vec<String>)> = Vec::new();
        for input in self.channels() {
            let Some(step) = self.first_stretch_of(&input) else {
                continue;
            };
            if !step.enabled || !step.linked_inputs.contains(&input) {
                continue;
            }
            let mut listed = step.linked_inputs.clone();
            listed.sort();
            listed.dedup();
            match groups.iter_mut().find(|(key, _)| *key == listed) {
                Some((_, members)) => members.push(input),
                None => groups.push((listed, vec![input])),
            }
        }
        groups
            .into_iter()
            .map(|(_, members)| members)
            .filter(|members| members.len() >= 2)
            .collect()
    }

    /// The inputs whose first stretch is resolved together with that of
    /// `input`, without `input` itself. Empty for an input stretched on its
    /// own.
    pub fn stretch_linked_with(&self, input: &str) -> Vec<String> {
        self.stretch_links()
            .into_iter()
            .find(|group| group.iter().any(|member| member == input))
            .map_or(Vec::new(), |group| {
                group.into_iter().filter(|member| member != input).collect()
            })
    }

    /// The input whose link the Stretch step `step` carries: the step is
    /// that input's first Stretch step. `None` for any other step.
    pub fn stretch_link_input(&self, step: Uuid) -> Option<String> {
        let input = self.step(step)?.1.band.clone()?;
        (self.first_stretch_of(&input)?.id == step).then_some(input)
    }

    /// The inputs whose first stretch can be linked with that of `input`:
    /// every other input with a Stretch step, in the document's order.
    pub fn stretches_to_link(&self, input: &str) -> Vec<String> {
        self.channels()
            .into_iter()
            .filter(|other| other != input && self.first_stretch_of(other).is_some())
            .collect()
    }

    /// Links the first stretches of `inputs`, so they are resolved
    /// together. Every one takes the stretch settings of the first input
    /// given, and leaves the group it was linked in before. Returns whether
    /// they were linked: each must be an input of the document with a
    /// Stretch step, and there must be two or more different inputs.
    pub fn link_stretches(&mut self, inputs: &[String]) -> bool {
        let mut linked: Vec<String> = Vec::new();
        for input in inputs {
            if !linked.contains(input) {
                linked.push(input.clone());
            }
        }
        let channels = self.channels();
        let steps: Option<Vec<Uuid>> = linked
            .iter()
            .map(|input| {
                self.first_stretch_of(input)
                    .filter(|_| channels.contains(input))
                    .map(|step| step.id)
            })
            .collect();
        let Some(steps) = steps.filter(|steps| steps.len() >= 2) else {
            return false;
        };
        let settings = self
            .step(steps[0])
            .and_then(|(_, step)| settings_of(step))
            .cloned();
        for input in &linked {
            self.unlink_stretch(input);
        }
        for id in steps {
            if let Some((_, step)) = self.step_mut(id) {
                step.linked_inputs = linked.clone();
                if let Some(settings) = &settings {
                    set_settings(step, settings);
                }
            }
        }
        true
    }

    /// Takes `input` out of the group its first stretch is linked in, so it
    /// is stretched on its own again with the settings it has. A group
    /// left with one input ends. Returns whether the input was linked.
    pub fn unlink_stretch(&mut self, input: &str) -> bool {
        let Some(listed) = self
            .first_stretch_of(input)
            .map(|step| step.linked_inputs.clone())
            .filter(|listed| !listed.is_empty())
        else {
            return false;
        };
        let left: Vec<String> = listed
            .iter()
            .filter(|other| *other != input)
            .cloned()
            .collect();
        for other in &listed {
            let Some(id) = self.first_stretch_of(other).map(|step| step.id) else {
                continue;
            };
            if let Some((_, step)) = self.step_mut(id) {
                step.linked_inputs = if other == input || left.len() < 2 {
                    Vec::new()
                } else {
                    left.clone()
                };
            }
        }
        true
    }

    /// Gives the stretch settings of the linked first stretch `changed` to
    /// the first stretches linked with it, so one stretch serves the
    /// group. Does nothing for any other step.
    pub(super) fn follow_linked_stretch(&mut self, changed: Uuid) {
        let Some((input, settings)) = self.step(changed).and_then(|(_, step)| {
            let input = step.band.clone()?;
            (step.kind.name() == op::STRETCH && !step.linked_inputs.is_empty())
                .then(|| settings_of(step).cloned())
                .flatten()
                .map(|settings| (input, settings))
        }) else {
            return;
        };
        // Only the input's first Stretch step carries the link.
        if self.first_stretch_of(&input).map(|step| step.id) != Some(changed) {
            return;
        }
        for other in self.stretch_linked_with(&input) {
            let Some(id) = self.first_stretch_of(&other).map(|step| step.id) else {
                continue;
            };
            if let Some((_, step)) = self.step_mut(id) {
                set_settings(step, &settings);
            }
        }
    }
}

/// A Stretch step's settings: its kind of stretch with that kind's
/// settings, and the sky floor and core compression beside it.
fn settings_of(step: &StepRecord) -> Option<&serde_json::Value> {
    match &step.kind {
        StepKind::Operation { settings, .. } => Some(settings),
        _ => None,
    }
}

fn set_settings(step: &mut StepRecord, new: &serde_json::Value) {
    if let StepKind::Operation { settings, .. } = &mut step.kind {
        *settings = new.clone();
    }
}
