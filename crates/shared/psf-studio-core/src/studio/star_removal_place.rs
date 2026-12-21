//! When a star removal runs: before the stretch, on the linear inputs, or
//! after it, on the layers as they are drawn.
//!
//! Before the stretch, the step is one of the inputs' Linear steps. The
//! stars it takes out are inputs of their own, such as `ha@stars`, which a
//! part of the picture shows and stretches.
//!
//! After the stretch, the step is in the layer stack. When one layer alone
//! shows the step's inputs, the step is that layer's own. Otherwise it is
//! a tool layer above the layers that show them, with a layer of the stars
//! it took out right above it. Either way the tool reads display values,
//! and its stars are kept unscreened, so the Screen blend puts them back
//! as they were.
//!
//! [`Document::set_star_removal_runs`] moves a step from one to the other,
//! as **Removes stars** in PSF Studio's inspector does.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::flow::{changes_input, flow_operations as op, new_tool_step_index, stars_layer};
use super::{
    adjustment_layer, input_group_members, input_group_of, Document, InputName, LayerRecord,
    LayerSource, Row, StageKind, StepKind, StudioError, STARS_SHOWN_KEY,
};

/// When a star removal runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StarRemovalRuns {
    /// On the linear inputs, when the picture is prepared.
    BeforeStretch,
    /// On the layers as they are drawn, after their stretches.
    AfterStretch,
}

impl StarRemovalRuns {
    pub const ALL: [Self; 2] = [Self::BeforeStretch, Self::AfterStretch];

    /// The choice, as a button reads.
    pub fn label(self) -> &'static str {
        match self {
            Self::BeforeStretch => "Before the stretch",
            Self::AfterStretch => "After the stretch",
        }
    }
}

/// What **Removes stars** does, for the inspector.
pub const STAR_REMOVAL_RUNS_HELP: &str = "Before the stretch, the tool reads the linear stacks. The stars become inputs of their own, which you stretch separately, for example with a Star stretch. After the stretch, the tool reads the layers as you see them. The stars go back with the Screen blend exactly as they were, in the picture's colors, so they need no matching. Before a removal after the stretch, stretch gently: what is black before the stars are removed stays black. Add contrast with a Curves layer above the Star removal layer.";

fn refuse(why: &str) -> StudioError {
    StudioError::Document(why.to_string())
}

/// Why a Star removal step whose tool is the Seiza star removal model
/// stays before the stretch.
pub const MODEL_RUNS_BEFORE_STRETCH: &str = "the Seiza star removal model reads linear images, so it removes stars before the stretch only. To remove stars after the stretch, choose another tool for the step first";

impl Document {
    /// When the Star removal step `step` runs. `None` for any other step.
    pub fn star_removal_runs(&self, step: Uuid) -> Option<StarRemovalRuns> {
        let (stage, record) = self.step(step)?;
        if record.kind.name() != op::STAR_REMOVAL {
            return None;
        }
        match stage {
            StageKind::Linear => Some(StarRemovalRuns::BeforeStretch),
            StageKind::Combine => Some(StarRemovalRuns::AfterStretch),
            _ => None,
        }
    }

    /// Moves the Star removal step `step` to run before the stretch or
    /// after it. The step keeps its id and its tool's settings. Returns the
    /// row that shows the step where it now is.
    ///
    /// **After the stretch.** The step leaves the Linear stage. The layers
    /// that show the inputs it took the stars out of decide where it goes:
    ///
    /// - one layer: the step becomes that layer's own, and adds its stars
    ///   back over the layer when a layer showed those stars before;
    /// - several layers in one group: a tool layer above the topmost of
    ///   them, in that group;
    /// - layers in several groups: a tool layer above the topmost of them,
    ///   in no group.
    ///
    /// A tool layer gets a layer of the stars it took out right above it,
    /// shown when a layer showed those stars before. The stars inputs the
    /// step made go: the layers that showed them, the steps that applied
    /// to them alone, and a group left with no member. Stars another Star
    /// removal step still takes out stay.
    ///
    /// **Before the stretch.** The step becomes a Linear step for the
    /// inputs its layer, or the layers beneath its tool layer, show: one
    /// input, the inputs of one group of stacks together, or every input.
    /// The layer of its stars goes. The stars become inputs once the tools
    /// have run, and PSF Studio then adds a layer for them as it does for
    /// any new Star removal step.
    ///
    /// A step whose tool runs before the stretch only
    /// ([`crate::tools::steps::before_stretch_only`]) is not moved after
    /// it.
    pub fn set_star_removal_runs(
        &mut self,
        step: Uuid,
        runs: StarRemovalRuns,
    ) -> Result<Row, StudioError> {
        let now = self
            .star_removal_runs(step)
            .ok_or_else(|| refuse("the step is not a star removal"))?;
        match (now, runs) {
            (StarRemovalRuns::BeforeStretch, StarRemovalRuns::AfterStretch) => {
                let provider = self
                    .step(step)
                    .and_then(|(_, record)| super::tool_of(record))
                    .and_then(|tool| tool["provider"].as_str());
                if provider.is_some_and(crate::tools::steps::before_stretch_only) {
                    return Err(refuse(MODEL_RUNS_BEFORE_STRETCH));
                }
                self.run_star_removal_after_stretch(step)
            }
            (StarRemovalRuns::AfterStretch, StarRemovalRuns::BeforeStretch) => {
                self.run_star_removal_before_stretch(step)
            }
            (StarRemovalRuns::BeforeStretch, StarRemovalRuns::BeforeStretch) => {
                let band = self.step(step).and_then(|(_, record)| record.band.clone());
                Ok(Row::InputStep {
                    channel: self
                        .inputs_reached(band.as_deref())
                        .into_iter()
                        .next()
                        .unwrap_or_default(),
                    step,
                })
            }
            (StarRemovalRuns::AfterStretch, StarRemovalRuns::AfterStretch) => {
                Ok(match self.layer_of_adjustment(step) {
                    Some(holder) => Row::Layer(holder),
                    None => Row::LayerStep {
                        layer: self.owner_of_step(step).unwrap_or_default(),
                        step,
                    },
                })
            }
        }
    }

    /// The layer whose own step `step` is.
    fn owner_of_step(&self, step: Uuid) -> Option<Uuid> {
        self.layers()
            .iter()
            .find(|layer| layer.steps.iter().any(|own| own.id == step))
            .map(|layer| layer.id)
    }

    /// Whether `layer` is drawn: it and every group around it are shown.
    fn layer_is_shown(&self, layer: &LayerRecord) -> bool {
        let mut at = Some(layer);
        let mut steps = 0;
        while let Some(layer) = at {
            if !layer.visible {
                return false;
            }
            steps += 1;
            if steps > self.layers().len() {
                break;
            }
            at = layer
                .group
                .and_then(|group| self.layers().iter().find(|other| other.id == group));
        }
        true
    }

    /// The group at the top level that `layer` is in, or the layer itself.
    fn outermost(&self, layer: Uuid) -> Uuid {
        let mut at = layer;
        for _ in 0..self.layers().len() {
            match self
                .layers()
                .iter()
                .find(|other| other.id == at)
                .and_then(|other| other.group)
            {
                Some(group) => at = group,
                None => break,
            }
        }
        at
    }

    fn run_star_removal_after_stretch(&mut self, step: Uuid) -> Result<Row, StudioError> {
        let record = self
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|record| record.id == step)
            .cloned()
            .ok_or_else(|| refuse("the step is not a star removal of the inputs"))?;
        // The stacks it takes the stars out of.
        let reached: Vec<String> = self
            .inputs_reached(record.band.as_deref())
            .into_iter()
            .filter(|input| input.is_stack())
            .collect();
        // The layers that show one of them, or a line made from one.
        let shown: Vec<(usize, Uuid, Option<Uuid>)> = self
            .layers()
            .iter()
            .enumerate()
            .filter(|(_, layer)| match &layer.source {
                LayerSource::Band { band } => {
                    !band.is_taken_out()
                        && !band.is_sum()
                        && reached.iter().any(|input| band.stack() == input)
                }
                _ => false,
            })
            .map(|(at, layer)| (at, layer.id, layer.group))
            .collect();
        let Some(&(_, top, top_group)) = shown.last() else {
            return Err(refuse(
                "no layer shows an input this step takes the stars out of",
            ));
        };
        // The stars no other Star removal step takes out once this one
        // has moved.
        let freed: Vec<String> = reached
            .iter()
            .filter(|input| {
                !self.stage(StageKind::Linear).steps.iter().any(|other| {
                    other.id != step
                        && other.kind.name() == op::STAR_REMOVAL
                        && changes_input(other, input)
                })
            })
            .cloned()
            .collect();
        // Whether `band` is the stars of a freed input, or of a group of
        // stacks whose inputs in the picture are all freed.
        let stacks = self.channels();
        let freed_stars = |band: &str| {
            band.taken_out_of().is_some_and(|of| {
                freed.iter().any(|input| input == of)
                    || input_group_members(of).is_some_and(|members| {
                        let mut present = members
                            .iter()
                            .filter(|member| stacks.contains(member))
                            .peekable();
                        present.peek().is_some() && present.all(|member| freed.contains(member))
                    })
            })
        };
        let star_layers: Vec<&LayerRecord> = self
            .layers()
            .iter()
            .filter(
                |layer| matches!(&layer.source, LayerSource::Band { band } if freed_stars(band)),
            )
            .collect();
        // The parts a removal kept apart go with it too, and only the
        // stars decide whether the stars layer starts shown.
        let stars_were_shown = star_layers.iter().any(|layer| {
            matches!(&layer.source, LayerSource::Band { band } if band.is_stars())
                && self.layer_is_shown(layer)
        });
        let star_layer_ids: Vec<Uuid> = star_layers.iter().map(|layer| layer.id).collect();
        let their_groups: Vec<Uuid> = star_layers.iter().filter_map(|layer| layer.group).collect();
        // The steps that apply to those stars alone, and the stars as
        // inputs.
        let star_steps: Vec<Uuid> = [StageKind::Sources, StageKind::Linear, StageKind::Stretch]
            .into_iter()
            .flat_map(|stage| &self.stage(stage).steps)
            .filter(|other| other.band.as_deref().is_some_and(freed_stars))
            .map(|other| other.id)
            .collect();

        let mut record = self
            .remove_step(step)
            .ok_or_else(|| refuse("the step is not in the document"))?;
        for id in star_layer_ids {
            self.remove_layer(id);
        }
        for group in their_groups {
            if self.group_members(group).next().is_none() {
                self.remove_layer(group);
            }
        }
        for id in star_steps {
            self.remove_step(id);
        }
        record.band = None;
        if let [(_, layer, _)] = shown[..] {
            if let StepKind::Operation { settings, .. } = &mut record.kind
                && let Some(tool) = settings.as_object_mut()
            {
                tool.insert(STARS_SHOWN_KEY.to_string(), stars_were_shown.into());
            }
            self.insert_layer_step(layer, record)?;
            return Ok(Row::LayerStep { layer, step });
        }
        let one_group = shown.iter().all(|(_, _, group)| *group == top_group);
        let beneath = if one_group { top } else { self.outermost(top) };
        let enabled = record.enabled;
        record.enabled = true;
        let mut holder = adjustment_layer(record);
        holder.visible = enabled;
        let holder_id = holder.id;
        self.insert_layer_above(Some(beneath), holder)?;
        let mut stars = stars_layer(step);
        stars.visible = stars_were_shown;
        self.insert_layer_above(Some(holder_id), stars)?;
        Ok(Row::Layer(holder_id))
    }

    fn run_star_removal_before_stretch(&mut self, step: Uuid) -> Result<Row, StudioError> {
        let holder = self.layer_of_adjustment(step);
        let owner = self.owner_of_step(step);
        // The layers whose inputs the tool reads.
        let read: Vec<&LayerRecord> = match (holder, owner) {
            (Some(holder), _) => {
                let layers = self.layers();
                let at = layers
                    .iter()
                    .position(|layer| layer.id == holder)
                    .expect("the holder is a layer");
                let group = layers[at].group;
                layers[..at]
                    .iter()
                    .filter(|layer| group.is_none() || self.is_within(layer, group))
                    .collect()
            }
            (None, Some(owner)) => self
                .layers()
                .iter()
                .filter(|layer| layer.id == owner || self.is_within(layer, Some(owner)))
                .collect(),
            (None, None) => return Err(refuse("the step does not belong to a layer")),
        };
        let stacks = self.channels();
        let mut inputs: Vec<String> = Vec::new();
        for layer in read {
            if let LayerSource::Band { band } = &layer.source
                && !band.is_taken_out()
                && !band.is_sum()
            {
                let stack = band.stack().to_string();
                if stacks.contains(&stack) && !inputs.contains(&stack) {
                    inputs.push(stack);
                }
            }
        }
        let band = match &inputs[..] {
            [] => return Err(refuse("no layer the step reads shows an input")),
            [one] => Some(one.clone()),
            [first, rest @ ..] => input_group_of(first)
                .filter(|(_, members)| rest.iter().all(|input| members.contains(input)))
                .map(|(group, _)| group),
        };
        // The layer of its stars goes with it.
        let stars: Vec<Uuid> = self
            .layers()
            .iter()
            .filter(
                |layer| matches!(layer.source, LayerSource::Step { step: of, .. } if of == step),
            )
            .map(|layer| layer.id)
            .collect();
        let enabled = holder
            .and_then(|holder| self.layers().iter().find(|layer| layer.id == holder))
            .map(|layer| layer.visible);
        let mut record = self
            .remove_step(step)
            .ok_or_else(|| refuse("the step is not in the document"))?;
        for id in stars {
            self.remove_layer(id);
        }
        if let StepKind::Operation { settings, .. } = &mut record.kind
            && let Some(tool) = settings.as_object_mut()
        {
            tool.remove(STARS_SHOWN_KEY);
        }
        if let Some(enabled) = enabled {
            record.enabled = enabled;
        }
        record.mask = None;
        record.opacity = 1.0;
        record.band = band.clone();
        let at = new_tool_step_index(self, band.as_deref().unwrap_or_default(), op::STAR_REMOVAL);
        self.insert_step(StageKind::Linear, at, record)?;
        // The input whose rows show it: the first it reaches.
        let listed = self
            .inputs_reached(band.as_deref())
            .into_iter()
            .next()
            .unwrap_or_else(|| inputs.remove(0));
        Ok(Row::InputStep {
            channel: listed,
            step,
        })
    }

    /// Whether `layer` is a member of `group`, at any depth.
    fn is_within(&self, layer: &LayerRecord, group: Option<Uuid>) -> bool {
        let mut at = layer.group;
        for _ in 0..self.layers().len() {
            match at {
                None => return false,
                Some(id) if Some(id) == group => return true,
                Some(id) => {
                    at = self
                        .layers()
                        .iter()
                        .find(|other| other.id == id)
                        .and_then(|other| other.group);
                }
            }
        }
        false
    }
}
