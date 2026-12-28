//! What a view of a document shows.
//!
//! A person picks three things, and each is always on screen:
//!
//! - **What:** one channel on its own, or the combined image.
//! - **Up to where:** the steps applied, from none to all of them. This is
//!   how a person sees an intermediate result.
//! - **With what stretch:** the stretch the document gives each channel, or
//!   the view stretch that is for looking only and is never saved.
//!
//! [`plan`] turns the choice and the document into what a canvas draws.
//! Nothing here knows of a toolkit or a GPU, so a canvas in a native window
//! and one in a web page draw the same thing from the same plan.
//!
//! Channels are never assumed to share settings. A step with a channel
//! applies to that channel; a step without one applies to every channel that
//! has no step of its own of the same kind.

use super::flow::flow_operations as op;
use super::InputName;
use super::{Document, LayerSource, StageKind, StepKind, StepRecord};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// What the view shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    /// One channel, drawn in gray.
    Channel(String),
    /// The layers blended, as the Combine stage does.
    Combined,
    /// One layer on its own, with its color. An adjustment layer has no
    /// pixels, so it is shown with the layers beneath it.
    Layer(Uuid),
    /// The layers from the bottom up to and including this one, blended.
    LayersUpTo(Uuid),
    /// The members of this layer's group from its bottom up to and
    /// including this one, blended on their own: what a tool in the group
    /// above them runs on.
    MembersUpTo(Uuid),
    /// One of the document's shared masks, drawn in gray: white where a
    /// layer that uses the mask shows.
    Mask(Uuid),
    /// The mask that limits this layer or group, drawn in gray: white
    /// where the layer applies in full. For a clipped layer it is the
    /// layer's own mask times the mask it is clipped by.
    LayerMask(Uuid),
}

/// The last step the view applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpTo {
    /// No step of this stage, and every step of the stages before it.
    StartOf(StageKind),
    /// This step and every step before it.
    Step(Uuid),
    /// Every step of this stage and of the stages before it.
    EndOf(StageKind),
    /// Every step of the document.
    Final,
}

/// The stretch a view draws linear samples with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayStretch {
    /// Each channel's own stretch, from the document. A channel the view
    /// has not stretched yet falls back to the view stretch.
    #[default]
    Document,
    /// An automatic stretch of each channel on its own, for looking only.
    /// It is not part of the document.
    Preview,
}

/// How many of one layer's own edits a view applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnUntil {
    /// The layer whose own edits are limited.
    pub layer: Uuid,
    /// The last of the layer's own edits the view applies. `None` applies
    /// none of them.
    pub after: Option<Uuid>,
}

/// A person's choice of view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub subject: Subject,
    pub up_to: UpTo,
    pub stretch: DisplayStretch,
    /// A limit on one layer's own edits, for a before and after of one of
    /// them. `None` applies every layer's own edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_until: Option<OwnUntil>,
}

/// The stretch one channel is drawn with.
#[derive(Clone, Debug, PartialEq)]
pub enum PlannedStretch {
    /// The channel's stretch steps the view applies, in order.
    Document(Vec<Uuid>),
    /// The view stretch.
    Preview,
    /// No stretch: the channel has no Stretch step that is on, and the
    /// view draws an Output stretch over its layer, which stretches it
    /// with the layers it is combined with. The view stretch would stretch
    /// it a second time, and no export applies the view stretch.
    Linear,
}

/// How one channel is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelPlan {
    pub channel: String,
    /// The background step that applies to the channel, if the view has
    /// reached one that is on.
    pub background: Option<Uuid>,
    /// The Linear steps that change the channel's samples when a store is
    /// prepared ([`super::changes_input`]), in order, that the view has
    /// reached and that are on: its tools, its deconvolution, its color
    /// group's tools and the background extraction. The channel is shown
    /// as the last of them left it.
    pub linear: Vec<Uuid>,
    pub stretch: PlannedStretch,
    /// Whether the channel's layer shows the input before the input's
    /// stretch ([`super::LayerRecord::before_stretch`]): the channel's
    /// Stretch steps are left out of `stretch`, and the input's steps
    /// after its stretch are not drawn on the layer. The Output stretch
    /// of the layer or of its group draws the channel.
    pub before_stretch: bool,
    /// The heals of this channel alone that the view applies, in order.
    /// They change the channel's samples before its stretch.
    pub heals: Vec<Uuid>,
}

/// One layer of a blended view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackEntry {
    /// A layer that shows a band: the layer, its place in
    /// [`ViewPlan::channels`], and the layer it is clipped to, if any. A
    /// clipped layer shows only inside that layer's mask, and not at all
    /// while that layer is hidden.
    Band {
        layer: Uuid,
        channel: usize,
        clip: Option<Uuid>,
    },
    /// A layer that adjusts the layers beneath it. Inside a group, those
    /// are the group's members beneath it.
    Adjustment { layer: Uuid },
    /// A layer of what a step made, such as the stars a star removal took
    /// out, and the layer it is clipped to, if any.
    Made { layer: Uuid, clip: Option<Uuid> },
    /// The start of a group's members. The entries up to the group's end
    /// blend together on their own, starting from nothing.
    GroupBegin { group: Uuid },
    /// The end of a group: its members' blend is treated as one layer with
    /// the group's opacity, blend, mask and own steps.
    GroupEnd { group: Uuid },
}

/// What a canvas draws for a view.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewPlan {
    /// The channels drawn: one for a channel view, each layer's for the
    /// combined view, bottom layer first.
    pub channels: Vec<ChannelPlan>,
    /// Every input of the document, as the view applies its steps: the
    /// background step and the stretch a computed mask reads an input
    /// with.
    pub inputs: Vec<ChannelPlan>,
    /// Whether the channels are blended with the layers' colors and blend
    /// modes. A channel on its own is drawn in gray.
    pub combined: bool,
    /// The layers drawn, bottom first, when the layers are blended.
    pub stack: Vec<StackEntry>,
    /// Whether the view shows one input's layer on its own. Such a layer
    /// is drawn in gray at full strength, as its input is, without its
    /// color, opacity or blend mode. A group on its own keeps its colors.
    /// A view that ends at one of the layer's own edits
    /// ([`View::own_until`]) is drawn without the layer's mask too: the
    /// scene leaves it out, because each own edit works on all of the
    /// layer.
    pub gray: bool,
    /// The drawn layers' own edits that the view applies: those that are
    /// on, up to the view's limit for a layer that has one.
    pub own_steps: Vec<Uuid>,
    /// What the view shows, in a sentence a person reads above the canvas.
    pub description: String,
}

impl Document {
    /// The composite an adjustment at this layer index reads, before
    /// applying the adjustment. Inside a group only its members count.
    pub fn view_beneath_layer(&self, at: usize) -> Option<View> {
        let layer = self.layers().get(at)?;
        let below = self.layers().get(at.checked_sub(1)?)?;
        if below.group != layer.group {
            return None;
        }
        Some(View {
            subject: match layer.group {
                Some(_) => Subject::MembersUpTo(below.id),
                None => Subject::LayersUpTo(below.id),
            },
            up_to: UpTo::EndOf(StageKind::Combine),
            stretch: DisplayStretch::Document,
            own_until: None,
        })
    }

    /// The document's channels, in the order of its sources.
    pub fn channels(&self) -> Vec<String> {
        self.stage(StageKind::Sources)
            .steps
            .iter()
            .filter_map(|step| step.band.clone())
            .collect()
    }

    /// Every step with its stage, in the order the steps apply.
    fn steps_in_order(&self) -> impl Iterator<Item = (StageKind, &StepRecord)> {
        self.stages()
            .iter()
            .flat_map(|stage| stage.steps.iter().map(|step| (stage.kind, step)))
    }
}

/// The steps a view reaches: those up to its last step, on or off.
fn applied(document: &Document, up_to: UpTo) -> Vec<(StageKind, &StepRecord)> {
    let position = |stage: StageKind| StageKind::ALL.iter().position(|kind| *kind == stage);
    let mut steps = Vec::new();
    for (stage, step) in document.steps_in_order() {
        let within = match up_to {
            UpTo::Final => true,
            UpTo::StartOf(end) => position(stage) < position(end),
            UpTo::EndOf(end) => position(stage) <= position(end),
            UpTo::Step(_) => true,
        };
        if !within {
            break;
        }
        steps.push((stage, step));
        if up_to == UpTo::Step(step.id) {
            break;
        }
    }
    steps
}

/// Plans no stretch for each channel of `stack` that would be drawn with the
/// view stretch and has an Output stretch drawn over its layer: an own step
/// of the layer or of a group it is in, or an adjustment layer above it,
/// at the top or in one of those groups. Such a channel is stretched once,
/// by the Output stretch, as it is in an export.
fn leave_linear_under_output_stretches(
    layers: &[super::LayerRecord],
    stack: &[StackEntry],
    own_steps: &[Uuid],
    channels: &mut [ChannelPlan],
) {
    let find = |id: &Uuid| layers.iter().find(|layer| layer.id == *id);
    let is_output_stretch = |step: &StepRecord| step.kind.name() == op::OUTPUT_STRETCH;
    let stretches_itself = |id: &Uuid| {
        find(id).is_some_and(|layer| {
            layer
                .steps
                .iter()
                .any(|step| own_steps.contains(&step.id) && is_output_stretch(step))
        })
    };
    // An adjustment layer is on while it is shown.
    let stretches_beneath = |id: &Uuid| {
        find(id).is_some_and(|layer| {
            layer.visible
                && layer
                    .source
                    .adjustment_step()
                    .is_some_and(is_output_stretch)
        })
    };
    // The groups whose members are being read, outermost first.
    let mut open: Vec<Uuid> = Vec::new();
    for (at, entry) in stack.iter().enumerate() {
        let (layer, channel) = match entry {
            StackEntry::GroupBegin { group } => {
                open.push(*group);
                continue;
            }
            StackEntry::GroupEnd { .. } => {
                open.pop();
                continue;
            }
            StackEntry::Band { layer, channel, .. } => (layer, *channel),
            StackEntry::Adjustment { .. } | StackEntry::Made { .. } => continue,
        };
        if channels[channel].stretch != PlannedStretch::Preview {
            continue;
        }
        let own = stretches_itself(layer) || open.iter().any(stretches_itself);
        // An adjustment layer changes the layers beneath it in its own
        // group, so one inside a group this layer is not in does not count.
        let mut inside_another = 0usize;
        let above = stack[at + 1..].iter().any(|later| match later {
            StackEntry::GroupBegin { .. } => {
                inside_another += 1;
                false
            }
            StackEntry::GroupEnd { .. } => {
                inside_another = inside_another.saturating_sub(1);
                false
            }
            StackEntry::Adjustment { layer } => inside_another == 0 && stretches_beneath(layer),
            StackEntry::Band { .. } | StackEntry::Made { .. } => false,
        });
        if own || above {
            channels[channel].stretch = PlannedStretch::Linear;
        }
    }
}

/// Plans each channel of `stack` without its Stretch steps where its layer,
/// or a group the layer is in, shows its inputs before their stretch
/// ([`super::LayerRecord::before_stretch`]) and has an Output stretch of
/// its own that is on.
///
/// The layer's own stretch counts wherever the view ends. A view that
/// ends before that stretch, as the one its samples are read from does,
/// shows the input before every stretch, which is what the layer's
/// stretch is worked out from.
fn show_before_stretch(
    layers: &[super::LayerRecord],
    stack: &[StackEntry],
    channels: &mut [ChannelPlan],
) {
    let shown_before = |id: &Uuid| {
        layers.iter().any(|layer| {
            layer.id == *id
                && layer.before_stretch
                && layer
                    .steps
                    .iter()
                    .any(|step| step.enabled && step.kind.name() == op::OUTPUT_STRETCH)
        })
    };
    let mut open: Vec<Uuid> = Vec::new();
    for entry in stack {
        match entry {
            StackEntry::GroupBegin { group } => open.push(*group),
            StackEntry::GroupEnd { .. } => {
                open.pop();
            }
            StackEntry::Band { layer, channel, .. }
                if shown_before(layer) || open.iter().any(shown_before) =>
            {
                channels[*channel].before_stretch = true;
                channels[*channel].stretch = PlannedStretch::Preview;
            }
            StackEntry::Band { .. } | StackEntry::Adjustment { .. } | StackEntry::Made { .. } => {}
        }
    }
}

/// The step named `operation` that applies to `channel`, if it is on. The
/// channel's own step decides when it has one, on or off: a channel whose
/// own step is off gets none, and does not fall back to the shared step.
/// Otherwise the step for every channel decides. The last such step counts.
fn step_for<'a>(
    steps: &[(StageKind, &'a StepRecord)],
    operation: &str,
    channel: &str,
) -> Option<&'a StepRecord> {
    let named = steps
        .iter()
        .map(|(_, step)| *step)
        .filter(|step| step.kind.name() == operation);
    named
        .clone()
        .rfind(|step| step.band.as_deref() == Some(channel))
        .or_else(|| named.rev().find(|step| step.band.is_none()))
        .filter(|step| step.enabled)
}

fn step_name(document: &Document, id: Uuid) -> String {
    document.step(id).map_or_else(
        || "a step that is gone".to_string(),
        |(_, step)| match &step.band {
            Some(band) => format!("{} ({band})", step.kind.name()),
            None => step.kind.name().to_string(),
        },
    )
}

fn stage_word(stage: StageKind) -> &'static str {
    match stage {
        StageKind::Sources => "Sources",
        StageKind::Linear => "Linear",
        StageKind::Stretch => "Stretch",
        StageKind::Combine => "Combine",
        StageKind::Finish => "Finish",
        StageKind::Export => "Export",
    }
}

/// What a canvas draws for `view` of `document`.
pub fn plan(document: &Document, view: &View) -> ViewPlan {
    let steps = applied(document, view.up_to);
    let channel_plan = |channel: &str| {
        // The stars a tool took out of an input are stretched as that
        // input is, so the two go back together, unless they have a
        // stretch of their own. A line with its continuum subtracted is
        // stretched as its channel.
        let stretches_of = |band: &str| -> Vec<Uuid> {
            steps
                .iter()
                .filter(|(_, step)| step.enabled && step.kind.name() == op::STRETCH)
                .filter(|(_, step)| step.band.as_deref() == Some(band))
                .map(|(_, step)| step.id)
                .collect()
        };
        let own = stretches_of(channel);
        let stretches = if own.is_empty() {
            let stretched_as = channel
                .taken_out_of()
                .or_else(|| channel.line_of())
                .unwrap_or(channel);
            stretches_of(stretched_as)
        } else {
            own
        };
        ChannelPlan {
            channel: channel.to_string(),
            background: step_for(&steps, op::BACKGROUND, channel).map(|step| step.id),
            linear: steps
                .iter()
                .filter(|(stage, step)| {
                    *stage == StageKind::Linear
                        && step.enabled
                        && super::changes_input(step, channel)
                })
                .map(|(_, step)| step.id)
                .collect(),
            stretch: if view.stretch == DisplayStretch::Document && !stretches.is_empty() {
                PlannedStretch::Document(stretches)
            } else {
                PlannedStretch::Preview
            },
            before_stretch: false,
            heals: steps
                .iter()
                .filter(|(stage, step)| {
                    *stage == StageKind::Linear
                        && step.enabled
                        && matches!(step.kind, StepKind::Heal { .. })
                        && step.band.as_deref() == Some(channel)
                })
                .map(|(_, step)| step.id)
                .collect(),
        }
    };

    // The layers a blended view draws, bottom first.
    let layers = document.layers();
    let place = |id: &Uuid| layers.iter().position(|layer| layer.id == *id);
    let drawn: &[super::LayerRecord] = match &view.subject {
        Subject::Channel(_) | Subject::Mask(_) | Subject::LayerMask(_) => &[],
        Subject::Combined => layers,
        Subject::LayersUpTo(id) => place(id).map_or(&[], |at| &layers[..=at]),
        Subject::MembersUpTo(id) => place(id).map_or(&[], |at| {
            // From the bottom of its group, however deep its members are.
            let low = layers[at]
                .group
                .and_then(|group| document.block_of(group))
                .map_or(0, |block| *block.start());
            &layers[low..=at]
        }),
        Subject::Layer(id) => match place(id) {
            // An adjustment has nothing to show alone.
            Some(at) if layers[at].source.is_adjustment() => &layers[..=at],
            // A group alone is its members and itself.
            Some(at) if layers[at].source == LayerSource::Group => {
                let low = document.block_of(*id).map_or(at, |block| *block.start());
                &layers[low..=at]
            }
            Some(at) => &layers[at..=at],
            None => &[],
        },
    };
    // One member alone is shown as it is, not as its group blends it. The
    // members of a group up to one are shown in the groups among them: the
    // groups they are all inside are left out below.
    let within_groups = drawn.len() != 1 || drawn[0].group.is_none();
    let gray = matches!(view.subject, Subject::Layer(_))
        && drawn.len() == 1
        && matches!(drawn[0].source, LayerSource::Band { .. });
    // The layer a clipped layer is clipped to: the nearest layer beneath it
    // in the same group that shows pixels or is a group, and is not itself
    // clipped.
    let clip_of = |layer: &super::LayerRecord| -> Option<Uuid> {
        let at = place(&layer.id)?;
        layers[..at]
            .iter()
            .rev()
            .filter(|other| other.group == layer.group)
            .find(|other| !other.clipped && !other.source.is_adjustment())
            .map(|other| other.id)
    };
    let combined = !matches!(view.subject, Subject::Channel(_));
    let mut channels = Vec::new();
    let mut stack = Vec::new();
    if let Subject::Channel(channel) = &view.subject {
        channels.push(channel_plan(channel));
    }
    // The groups a view of one layer or of a group's members is inside,
    // which it does not draw: it shows them on their own.
    let outside: Vec<Uuid> = match &view.subject {
        Subject::Layer(id) | Subject::MembersUpTo(id) => document.ancestors(*id),
        _ => Vec::new(),
    };
    // Groups that blend on their own and hold no layer that shows pixels,
    // however deep. Such a group's blend starts from black, so drawing it
    // would cover the layers beneath it with black; the adjustments in it
    // have no members beneath them to change. It is not drawn.
    let hollow: Vec<Uuid> = layers
        .iter()
        .filter(|group| group.source == LayerSource::Group && !group.pass_through)
        .filter(|group| {
            document.block_of(group.id).is_some_and(|block| {
                !layers[block]
                    .iter()
                    .any(|member| member.source.shows_pixels())
            })
        })
        .map(|group| group.id)
        .collect();
    // The groups whose members are being listed, outermost first.
    let mut open: Vec<Uuid> = Vec::new();
    for layer in drawn {
        // The groups this layer is drawn in, outermost first: a group is
        // drawn in itself, its end closing it.
        // A group whose layers pass through is not drawn as a group: they
        // blend straight onto the layers beneath.
        let passes = |group: &Uuid| {
            layers
                .iter()
                .any(|layer| layer.id == *group && layer.pass_through)
        };
        let mut chain: Vec<Uuid> = if within_groups {
            document
                .ancestors(layer.id)
                .into_iter()
                .filter(|group| !outside.contains(group) && !passes(group))
                .collect()
        } else {
            Vec::new()
        };
        if layer.source == LayerSource::Group && !layer.pass_through {
            chain.push(layer.id);
        }
        if chain.iter().any(|group| hollow.contains(group)) {
            continue;
        }
        // A layer clipped to a group that is not drawn shows nothing, as a
        // layer clipped to an empty one does.
        let clip = layer.clipped.then(|| clip_of(layer)).flatten();
        if clip.is_some_and(|base| hollow.contains(&base)) {
            continue;
        }
        while !chain.starts_with(&open) {
            let group = open.pop().expect("a group that is open");
            stack.push(StackEntry::GroupEnd { group });
        }
        for group in chain[open.len()..].iter().copied() {
            stack.push(StackEntry::GroupBegin { group });
            open.push(group);
        }
        match &layer.source {
            LayerSource::Band { band } => {
                stack.push(StackEntry::Band {
                    layer: layer.id,
                    channel: channels.len(),
                    clip,
                });
                channels.push(channel_plan(band));
            }
            LayerSource::Adjust { .. } | LayerSource::Adjustment { .. } => {
                stack.push(StackEntry::Adjustment { layer: layer.id })
            }
            LayerSource::Group if layer.pass_through => {}
            LayerSource::Group => {
                stack.push(StackEntry::GroupEnd { group: layer.id });
                open.pop();
            }
            // A layer of what a step made, such as the stars a star
            // removal took out.
            // And a layer that shows a file.
            LayerSource::Step { .. } | LayerSource::File { .. } => stack.push(StackEntry::Made {
                layer: layer.id,
                clip,
            }),
        }
    }
    // A view that stops inside groups shows them as far as they go.
    while let Some(group) = open.pop() {
        stack.push(StackEntry::GroupEnd { group });
    }
    let own_steps: Vec<Uuid> = drawn
        .iter()
        // A group that is not drawn has no steps of its own drawn.
        .filter(|layer| !hollow.contains(&layer.id))
        .flat_map(|layer| {
            let limit = view.own_until.filter(|limit| limit.layer == layer.id);
            let count = match limit {
                None => layer.steps.len(),
                Some(OwnUntil { after: None, .. }) => 0,
                Some(OwnUntil {
                    after: Some(last), ..
                }) => layer
                    .steps
                    .iter()
                    .position(|step| step.id == last)
                    .map_or(layer.steps.len(), |at| at + 1),
            };
            layer.steps[..count]
                .iter()
                .filter(|step| step.enabled)
                .map(|step| step.id)
        })
        .collect();
    show_before_stretch(layers, &stack, &mut channels);
    if view.stretch == DisplayStretch::Document {
        leave_linear_under_output_stretches(layers, &stack, &own_steps, &mut channels);
    }
    let layer_name = |id: &Uuid| {
        place(id).map_or_else(
            || "a layer that is gone".to_string(),
            |at| layers[at].name.clone(),
        )
    };
    let what = match &view.subject {
        Subject::Channel(channel) => format!("{channel} on its own"),
        Subject::Mask(id) => format!(
            "The mask {}",
            document
                .mask(*id)
                .map_or("that is gone", |mask| mask.name.as_str())
        ),
        Subject::LayerMask(id) => format!("The mask that limits {}", layer_name(id)),
        Subject::Combined => "The combined image".to_string(),
        Subject::Layer(id) => match place(id) {
            Some(at) if layers[at].source.is_adjustment() => {
                format!("{} over the layers beneath it", layer_name(id))
            }
            _ if gray => format!("The layer {} on its own, in gray", layer_name(id)),
            _ => format!("The layer {} on its own", layer_name(id)),
        },
        Subject::LayersUpTo(id) => format!("The layers up to {}", layer_name(id)),
        Subject::MembersUpTo(id) => {
            format!(
                "The members of its group up to {}, on their own",
                layer_name(id)
            )
        }
    };
    let reached = match view.up_to {
        UpTo::Final => "with every step".to_string(),
        UpTo::StartOf(stage) => format!("before the {} stage", stage_word(stage)),
        UpTo::EndOf(stage) => format!("after the {} stage", stage_word(stage)),
        UpTo::Step(id) => format!("after {}", step_name(document, id)),
    };
    let previewed = channels
        .iter()
        .filter(|channel| channel.stretch == PlannedStretch::Preview)
        .count();
    let stretch = if previewed == 0 {
        "the document's stretch".to_string()
    } else if view.stretch == DisplayStretch::Preview {
        "the view stretch, not saved".to_string()
    } else if previewed == channels.len() {
        "the view stretch, not saved, because the view stops before the stretch".to_string()
    } else {
        format!(
            "the document's stretch, and the view stretch, not saved, for the {previewed} channel(s) not stretched yet"
        )
    };
    ViewPlan {
        inputs: document
            .channels()
            .iter()
            .map(|channel| channel_plan(channel))
            .collect(),
        channels,
        combined,
        stack,
        gray,
        own_steps,
        description: format!("{what}, {reached}, drawn with {stretch}."),
    }
}

/// Whether a channel's own step of this kind applies in place of the one
/// every channel shares. An adjustment, a tool and a deconvolution of one
/// channel run as well as the shared one.
pub fn replaces_shared_step(stage: StageKind, step: &StepRecord) -> bool {
    matches!(step.kind, StepKind::Operation { .. })
        && !super::is_input_adjustment(stage, step)
        && !super::is_tool_step(step)
        && step.kind.name() != super::flow_operations::DECONVOLUTION
}

/// The step every channel shares that `own`, one channel's step, applies in
/// place of. `None` for a step that is not a channel's own, or that no
/// shared step would replace.
pub fn shared_step_of(document: &Document, own: Uuid) -> Option<Uuid> {
    let (stage, step) = document.step(own)?;
    step.band.as_ref()?;
    if !replaces_shared_step(stage, step) {
        return None;
    }
    document
        .stage(stage)
        .steps
        .iter()
        .find(|other| other.band.is_none() && other.kind.name() == step.kind.name())
        .map(|other| other.id)
}

/// Whether a step belongs in the list a person sees while viewing
/// `subject`: every step for the combined view, and for a channel its own
/// steps and the steps for every channel.
pub fn step_shown_for(step: &StepRecord, subject: &Subject) -> bool {
    match (subject, &step.band) {
        (Subject::Channel(channel), Some(band)) => band == channel,
        _ => true,
    }
}

/// Gives `channel` its own copy of a step that applies to every channel,
/// placed right after it, and returns the copy's id. The channel's own step
/// then applies to it in place of the shared one, so its settings can
/// differ from the other channels'.
///
/// Returns the existing step when the channel already has one.
pub fn own_step_for_channel(document: &mut Document, shared: Uuid, channel: &str) -> Option<Uuid> {
    let (stage, step) = document.step(shared)?;
    if step.band.is_some() {
        return None;
    }
    let StepKind::Operation { operation, .. } = &step.kind else {
        return None;
    };
    let existing = document
        .stage(stage)
        .steps
        .iter()
        .find(|other| other.kind.name() == operation && other.band.as_deref() == Some(channel))
        .map(|other| other.id);
    if existing.is_some() {
        return existing;
    }
    let index = document
        .stage(stage)
        .steps
        .iter()
        .position(|other| other.id == shared)?;
    let mut own = StepRecord::new(step.kind.clone()).for_band(channel);
    own.enabled = step.enabled;
    own.mask = step.mask.clone();
    own.opacity = step.opacity;
    let id = own.id;
    document.insert_step(stage, index + 1, own).ok()?;
    Some(id)
}
