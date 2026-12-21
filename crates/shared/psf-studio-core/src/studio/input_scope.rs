//! What a step of the inputs applies to: one input, the inputs of its group
//! together, or every input.
//!
//! A step's band says it ([`StepRecord::band`]): an input's name, a group's
//! name, or none for every input. The groups are the groups of channel
//! stacks ([`stack_groups`]) and, for each, the inputs a tool made from its
//! stacks, such as `rgb@stars` for the stars a star removal took out of red,
//! green and blue. **Applies to** in PSF Studio's inspector moves a step among these
//! with [`Document::set_input_step_scope`], as it moves a layer's step among
//! a layer, a group and the stack ([`super::StepScope`]).

use super::flow::{flow_operations as op, is_tool_step};
use super::input_name::numbered;
use super::InputName;
use super::{Document, StageKind, StepKind, StepRecord, StudioError, ADJUSTMENT_NAMES};
use crate::image_steps::Accepts;
use uuid::Uuid;

/// What a step of the inputs applies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputScope {
    /// One input alone.
    Input(String),
    /// The inputs of a group, by the group's band: `rgb`, `lines`, or the
    /// stars of one of them, such as `rgb@stars`. A tool on a color group
    /// runs on its inputs combined into one color image; an adjustment or a
    /// deconvolution applies to each of them.
    Group(String),
    /// Every input, the stars and lines a tool took out among them.
    Every,
}

/// The groups of channel stacks: each group's band and its inputs, in the
/// order a color image made of them holds them. This table is the one place
/// that says which inputs go together; everything else asks
/// [`input_group_members`] and [`input_group_of`].
const STACK_GROUPS: [(&str, &[&str]); 2] = [
    ("rgb", &["red", "green", "blue"]),
    ("lines", &["sii", "ha", "oiii"]),
];

/// The groups of channel stacks, by band, with each one's inputs.
pub fn stack_groups() -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
    STACK_GROUPS.iter().copied()
}

/// The inputs of the group named `band`, such as `red`, `green` and `blue`
/// for `rgb`, or their stars for `rgb@stars`. A numbered group is a
/// further set of stacks: `red.2`, `green.2` and `blue.2` for `rgb.2`.
/// `None` when `band` names no group.
pub fn input_group_members(band: &str) -> Option<Vec<String>> {
    let (_, suffix) = band.stack_and_suffix();
    let (group, number) = band.role_and_number();
    stack_groups()
        .find(|(name, _)| *name == group)
        .map(|(_, members)| {
            members
                .iter()
                .map(|member| format!("{}{suffix}", numbered(member, number)))
                .collect()
        })
}

/// The group `channel` is in, by the group's band, with the group's
/// inputs: a group of stacks for a stack, and for an input a tool made from
/// a stack, the group of the inputs made the same way from that group.
pub fn input_group_of(channel: &str) -> Option<(String, Vec<String>)> {
    let (_, suffix) = channel.stack_and_suffix();
    let (role, number) = channel.role_and_number();
    let (group, _) = stack_groups().find(|(_, members)| members.contains(&role))?;
    let band = format!("{}{suffix}", numbered(group, number));
    let members = input_group_members(&band)?;
    Some((band, members))
}

/// What a step's `band` is while set `number` of a picture's stacks is
/// prepared, or `None` when the step is not for that set.
///
/// A picture with several stacks of a channel is prepared a set at a time
/// ([`super::numbered`]): set 2 is each channel's second stack, with the
/// first stack of a channel that has no second. `own` are the roles whose
/// stack in the set is the set's own. While a set is prepared its stacks
/// go by their roles' plain names, so the same code prepares every set:
///
/// - A step for one of the set's own stacks, or for what a tool made from
///   it, takes the plain name: `ha.2@stars` is `ha@stars` in set 2. A
///   step for another stack of that channel is not for this set.
/// - A step for the first stack of a channel the set has no stack of
///   stays, so that stack is prepared as it is in the first set, for the
///   steps of this set that read it.
/// - A step for the set's group, `rgb.2`, takes the group's plain name. A
///   step for the first set's group stays only when the set has none of
///   that group's stacks.
pub fn band_in_set(band: &str, number: u32, own: &[&str]) -> Option<String> {
    let (role, of_set) = band.role_and_number();
    // What follows the stack's name: how the input was made from it.
    let rest = &band[band.stack().len()..];
    let plain = || format!("{role}{rest}");
    match stack_groups().find(|(name, _)| *name == role) {
        Some((_, members)) => {
            if of_set == number {
                Some(plain())
            } else {
                (of_set == 1 && !members.iter().any(|member| own.contains(member)))
                    .then(|| band.to_string())
            }
        }
        None if own.contains(&role) => (of_set == number).then(plain),
        None => (of_set == 1).then(|| band.to_string()),
    }
}

/// Whether `band` names a group of inputs rather than one input.
pub fn is_input_group(band: &str) -> bool {
    input_group_members(band).is_some()
}

/// Whether `step`, in `stage`, is an adjustment of the inputs: a step on
/// display values after an input's stretch, such as Exposure or Curves.
/// The canvas draws such a step by its operation's name, so a step of an
/// adjustment's name counts whatever samples it is marked to accept.
pub fn is_input_adjustment(stage: StageKind, step: &StepRecord) -> bool {
    stage == StageKind::Stretch
        && matches!(&step.kind, StepKind::Operation { accepts, operation, .. }
            if *accepts == Accepts::Display || ADJUSTMENT_NAMES.contains(&operation.as_str()))
}

impl Document {
    /// What the input step `step` applies to, from its band. `None` for a
    /// step that is not a step of the inputs.
    pub(crate) fn input_step_scope(&self, step: Uuid) -> Option<InputScope> {
        let (stage, record) = self.step(step)?;
        if !matches!(stage, StageKind::Linear | StageKind::Stretch) {
            return None;
        }
        Some(match record.band.as_deref() {
            None => InputScope::Every,
            Some(band) if is_input_group(band) => InputScope::Group(band.to_string()),
            Some(band) => InputScope::Input(band.to_string()),
        })
    }

    /// The group of inputs that the group of layers `group` shows together,
    /// by its band: every layer in the group that shows pixels shows an
    /// input of one group of inputs, and between them they show each input
    /// of it the picture has. Adjustment layers among them do not count;
    /// a nested group, a file or a tool's image does, so there is none.
    ///
    /// For such a group of layers, an adjustment of the group of inputs
    /// that is set to work on them combined ([`StepRecord::combined`]) is
    /// drawn once, on what the layers make together, as a group of layers'
    /// own step is, in place of once on each input. A color step then
    /// works on the color image: Saturation or White balance of red, green
    /// and blue changes the picture's color, where on each input alone it
    /// could only change one tinted channel.
    pub fn inputs_shown_together(&self, group: Uuid) -> Option<String> {
        let mut shown = Vec::new();
        for member in self.group_members(group) {
            match &member.source {
                super::LayerSource::Band { band } => shown.push(band.clone()),
                source if source.is_adjustment() => {}
                _ => return None,
            }
        }
        let (band, members) = input_group_of(shown.first()?)?;
        let channels = self.channels();
        let present: Vec<&String> = members
            .iter()
            .filter(|member| channels.contains(member))
            .collect();
        let whole = present.len() >= 2
            && present.iter().all(|member| shown.contains(member))
            && shown.iter().all(|band| members.contains(band));
        whole.then_some(band)
    }

    /// The stacks the group of layers `group` combines, when stretching
    /// can move between them and the group: the group shows a whole group
    /// of channel stacks and nothing else
    /// ([`Self::inputs_shown_together`]). Stars and lines a tool made keep
    /// their own ways of being stretched.
    fn stacks_combined_by(&self, group: Uuid) -> Option<Vec<String>> {
        let band = self.inputs_shown_together(group)?;
        if !stack_groups().any(|(name, _)| name == band) {
            return None;
        }
        let channels = self.channels();
        Some(
            input_group_members(&band)?
                .into_iter()
                .filter(|member| channels.contains(member))
                .collect(),
        )
    }

    /// Whether the group of layers `group` is stretched after its inputs
    /// are combined, while they are still linear: the group has an Output
    /// stretch of its own that is on, and none of its inputs has a Stretch
    /// step that is on. `None` for a group of layers the choice is not
    /// offered for ([`Self::set_stretch_after_combining`]).
    pub fn stretches_after_combining(&self, group: Uuid) -> Option<bool> {
        let inputs = self.stacks_combined_by(group)?;
        let own = self
            .layers()
            .iter()
            .find(|layer| layer.id == group)?
            .steps
            .iter()
            .any(|step| step.enabled && step.kind.name() == op::OUTPUT_STRETCH);
        let each = self.stage(StageKind::Stretch).steps.iter().any(|step| {
            step.enabled
                && step.kind.name() == op::STRETCH
                && step.band.as_ref().is_some_and(|band| inputs.contains(band))
        });
        Some(own && !each)
    }

    /// Moves the stretch of the inputs a group of layers combines between
    /// the two places it can be, for a group that shows a whole group of
    /// channel stacks and nothing else:
    ///
    /// - `after`: the inputs stay linear and are combined so, and the
    ///   group is stretched as one image. Each input's Stretch steps are
    ///   turned off, and the group gets an Output stretch of its own, or
    ///   the one it has is turned on.
    /// - not `after`: each input is stretched and then combined. The
    ///   inputs' Stretch steps are turned on, and the group's own Output
    ///   stretch off.
    ///
    /// The steps turned off stay in the document with their settings, so
    /// the choice goes back and forth. Returns whether the group takes the
    /// choice.
    pub fn set_stretch_after_combining(&mut self, group: Uuid, after: bool) -> bool {
        let Some(inputs) = self.stacks_combined_by(group) else {
            return false;
        };
        let stretches: Vec<Uuid> = self
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .filter(|step| {
                step.kind.name() == op::STRETCH
                    && step.band.as_ref().is_some_and(|band| inputs.contains(band))
            })
            .map(|step| step.id)
            .collect();
        for id in stretches {
            self.set_step_enabled(id, !after);
        }
        let own: Vec<Uuid> =
            self.layers()
                .iter()
                .find(|layer| layer.id == group)
                .map_or(Vec::new(), |layer| {
                    layer
                        .steps
                        .iter()
                        .filter(|step| step.kind.name() == op::OUTPUT_STRETCH)
                        .map(|step| step.id)
                        .collect()
                });
        if own.is_empty() && after {
            let step = StepRecord::new(StepKind::Operation {
                operation: op::OUTPUT_STRETCH.to_string(),
                accepts: Accepts::Display,
                settings: super::starting_settings(op::OUTPUT_STRETCH),
            });
            return self.insert_layer_step(group, step).is_ok();
        }
        for id in own {
            self.set_step_enabled(id, after);
        }
        true
    }

    /// The adjustments of a group of inputs that are drawn on the group of
    /// layers `group`, on what its members make together: those set to
    /// work on the inputs combined ([`StepRecord::combined`]), when the
    /// group of layers shows that group of inputs
    /// ([`Self::inputs_shown_together`]). In the order they run, each with
    /// the first of the inputs it is listed under.
    pub fn combined_steps_on(&self, group: Uuid) -> Vec<(&StepRecord, String)> {
        let Some(band) = self.inputs_shown_together(group) else {
            return Vec::new();
        };
        let channels = self.channels();
        let Some(first) = input_group_members(&band)
            .unwrap_or_default()
            .into_iter()
            .find(|member| channels.contains(member))
        else {
            return Vec::new();
        };
        self.stage(StageKind::Stretch)
            .steps
            .iter()
            .filter(|step| {
                step.combined
                    && step.band.as_deref() == Some(band.as_str())
                    && is_input_adjustment(StageKind::Stretch, step)
            })
            .map(|step| (step, first.clone()))
            .collect()
    }

    /// The scopes the input step `step`, listed under `channel`, can be
    /// given, in the order a person is offered them: `channel` alone, its
    /// group, every input. Empty for a step whose scope is not a choice:
    ///
    /// - An adjustment takes all three.
    /// - A tool or a deconvolution takes all three too, on stars as on
    ///   stacks. A tool for a group runs on its inputs combined into one
    ///   color image; one for every input runs on each input alone. A line
    ///   with its continuum subtracted takes none: it is made after the
    ///   tools run, from its input.
    /// - A Star stretch takes the stars of one input, or of its group
    ///   together, so each star keeps its color.
    /// - A stretch, a background extraction and the other steps that set
    ///   how an input is treated keep their own choice: an input's own step
    ///   takes the place of the one for every input.
    pub(crate) fn input_scopes(&self, step: Uuid, channel: &str) -> Vec<InputScope> {
        let Some((stage, record)) = self.step(step) else {
            return Vec::new();
        };
        // A group the picture has one input of is that input.
        let group = super::nesting_group(self, channel).map(|(band, _)| InputScope::Group(band));
        let alone = InputScope::Input(channel.to_string());
        if is_input_adjustment(stage, record) {
            let mut scopes = vec![alone];
            scopes.extend(group);
            scopes.push(InputScope::Every);
            return scopes;
        }
        // A Star stretch stretches the stars of one input alone, or of its
        // group together.
        if record.kind.name() == op::STAR_STRETCH {
            let mut scopes = vec![alone];
            scopes.extend(group);
            return scopes;
        }
        // A line with its continuum subtracted, and a sum of lines, are
        // made after the tools run. A part a star removal kept apart from
        // the stars is made by that removal, and no tool runs on it.
        let runs = stage == StageKind::Linear
            && (is_tool_step(record) || record.kind.name() == op::DECONVOLUTION)
            && !channel.is_line()
            && !channel.is_sum()
            && !channel.is_star_part();
        if runs {
            let mut scopes = vec![alone];
            scopes.extend(group);
            scopes.push(InputScope::Every);
            return scopes;
        }
        Vec::new()
    }

    /// Gives the input step `step`, listed under `channel`, the scope
    /// `scope`, which must be one of [`Self::input_scopes`]. The step keeps
    /// its id, settings, mask and place among the steps that run; an
    /// adjustment that reaches more inputs moves after their stretches, so
    /// each lists it after its stretch.
    pub(crate) fn set_input_step_scope(
        &mut self,
        step: Uuid,
        channel: &str,
        scope: InputScope,
    ) -> Result<(), StudioError> {
        if !self.input_scopes(step, channel).contains(&scope) {
            return Err(StudioError::Document(format!(
                "this step cannot apply to {}",
                scope_words(self, &scope)
            )));
        }
        let (stage, adjustment) = match self.step(step) {
            Some((stage, record)) => (stage, is_input_adjustment(stage, record)),
            None => return Err(StudioError::Document("the step is gone".to_string())),
        };
        let band = match &scope {
            InputScope::Input(input) => Some(input.clone()),
            InputScope::Group(group) => Some(group.clone()),
            InputScope::Every => None,
        };
        let steps = &self.stage(stage).steps;
        let Some(mut at) = steps.iter().position(|other| other.id == step) else {
            return Err(StudioError::Document("the step is gone".to_string()));
        };
        if adjustment {
            // The last stretch of an input the adjustment now applies to.
            let reaches = |other: &StepRecord| match &scope {
                InputScope::Every => true,
                InputScope::Group(group) => other.band.as_deref().is_none_or(|band| {
                    band == group
                        || input_group_members(group)
                            .is_some_and(|members| members.iter().any(|member| member == band))
                }),
                InputScope::Input(input) => other.band.as_deref().is_none_or(|band| band == input),
            };
            let last_stretch = steps
                .iter()
                .rposition(|other| other.kind.name() == op::STRETCH && reaches(other));
            // Taking the step out moves the stretch one place up, so the
            // stretch's old index is the place after it.
            if let Some(last) = last_stretch.filter(|last| *last > at) {
                at = last;
            }
        }
        let mut moved = self
            .remove_step(step)
            .ok_or_else(|| StudioError::Document("the step is gone".to_string()))?;
        moved.band = band;
        self.insert_step(stage, at, moved)
    }
}

/// What `scope` covers, in a few words, for a message.
fn scope_words(document: &super::Document, scope: &InputScope) -> String {
    match scope {
        InputScope::Input(input) => document.input_label(input),
        InputScope::Group(group) => group.clone(),
        InputScope::Every => "every input".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A further set of stacks is a group of its own, named by its number.
    #[test]
    fn numbered_stacks_group_with_their_own_set() {
        assert_eq!(
            input_group_members("rgb.2").unwrap(),
            ["red.2", "green.2", "blue.2"]
        );
        assert_eq!(
            input_group_members("lines.2@stars").unwrap(),
            ["sii.2@stars", "ha.2@stars", "oiii.2@stars"]
        );
        assert_eq!(
            input_group_of("ha.2@line").unwrap().0,
            "lines.2@line".to_string()
        );
        assert_eq!(input_group_of("red").unwrap().0, "rgb".to_string());
        assert!(is_input_group("rgb.2") && !is_input_group("red.2"));
        assert_eq!(input_group_of("luminance.2"), None);
    }

    /// While a set is prepared, its stacks go by their plain names and the
    /// steps of other sets are left out.
    #[test]
    fn a_set_s_steps_take_the_plain_names() {
        let all = ["red", "green", "blue", "ha"];
        // The first set keeps its own steps and no numbered ones.
        assert_eq!(band_in_set("ha", 1, &all), Some("ha".into()));
        assert_eq!(band_in_set("rgb@stars", 1, &all), Some("rgb@stars".into()));
        assert_eq!(band_in_set("ha.2", 1, &all), None);
        assert_eq!(band_in_set("rgb.2", 1, &all), None);
        // The second set has a second H-alpha and nothing else.
        let own = ["ha"];
        assert_eq!(band_in_set("ha.2", 2, &own), Some("ha".into()));
        assert_eq!(band_in_set("ha.2@stars", 2, &own), Some("ha@stars".into()));
        assert_eq!(band_in_set("ha", 2, &own), None);
        assert_eq!(band_in_set("ha.3", 2, &own), None);
        // Red is the first set's there, prepared as it is in that set.
        assert_eq!(band_in_set("red", 2, &own), Some("red".into()));
        assert_eq!(band_in_set("rgb", 2, &own), Some("rgb".into()));
        // The first set's group of lines is not this set's.
        assert_eq!(band_in_set("lines", 2, &own), None);
        assert_eq!(band_in_set("lines.2", 2, &own), Some("lines".into()));
    }
}
