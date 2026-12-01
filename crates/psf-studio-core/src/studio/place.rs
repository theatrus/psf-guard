//! One tree for a whole document, and the places in it a canvas can show.
//!
//! The tree reads bottom to top, as a layer panel does: a row uses
//! everything below it. On screen, top to bottom ([`tree_rows`]):
//!
//! - **Picture.** The final picture, the steps on the combined picture
//!   with the last to run on top, and the layers combined.
//! - **Layers.** Each shows one input in one color, with the edits that
//!   belong to that layer alone listed under it, and the adjustments that
//!   change every layer beneath them listed between layers. The layer
//!   drawn last is on top.
//! - **Masks.** The masks the layers above them are limited by, made from
//!   the inputs below them.
//! - **Stars.** The stars and lines the tools took out of the inputs
//!   below them. Each is a group: its own row is the input as the layers
//!   receive it, its steps follow with the last to run on top, and its
//!   bottom row is what the tool took out, before any step.
//! - **Inputs.** Each input is a group likewise, and its bottom row is
//!   the channel stack before any step.
//!
//! A person selects a [`Row`]. A canvas pane shows a [`Place`]: the result
//! up to and including a row. By default the pane shows the selected row's
//! place, so there is one choice to make, not one for what to edit and
//! another for what to look at. A pane may be pinned to keep its place while
//! the selection moves, and a canvas may be split into several panes
//! ([`Split`]).
//!
//! Nothing here knows of a toolkit or a GPU.

use super::palette::channel_label;
use super::view::{plan, DisplayStretch, OwnUntil, PlannedStretch, Subject, UpTo, View};
use super::{Document, StageKind};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

/// A row of the tree: what a person selects and edits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Row {
    /// An input as the layers receive it: after every step of its own that
    /// is on. A selection stored before [`Row::InputStack`] existed meant
    /// the stack; it now reads as this row, the head of the same group.
    Input(String),
    /// An input before any step: the channel stack as it was made, or, for
    /// the stars or the line a tool took out of an input, what the tool
    /// took out. The bottom row of the input's group.
    InputStack(String),
    /// A step, as it applies to one input. A step of a group of inputs is
    /// listed once, under the group's row, with `channel` its first input
    /// in the picture: its place is that input after the step.
    InputStep { channel: String, step: Uuid },
    /// The head of a group of inputs that the tree nests its members under:
    /// a color group such as red, green and blue, or the stars a star
    /// removal took out of a color group's inputs. `band` is the group's
    /// band, as its steps record it ([`super::input_group_members`]), and
    /// `first` its first input in the picture, which the row shows.
    InputGroup { band: String, first: String },
    /// A layer of the stack: one that shows an input, or an adjustment of
    /// the layers beneath it.
    Layer(Uuid),
    /// An edit that belongs to one layer: an adjustment or a heal.
    LayerStep { layer: Uuid, step: Uuid },
    /// One of the masks layers share.
    Mask(Uuid),
    /// The mask that limits one layer or group, named by the layer: its
    /// own mask and, for a clipped layer, the mask it is clipped by. Edits
    /// made with this row selected are edits of the layer.
    LayerMask(Uuid),
    /// Every layer, blended.
    Combined,
    /// A step on the combined picture.
    Finish(Uuid),
    /// The picture with every step.
    Final,
}

/// What a canvas pane shows: the result up to and including a row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// One input in gray, after `after` and the steps before it. `None` is
    /// the input as it was stacked.
    Input {
        channel: String,
        after: Option<Uuid>,
    },
    /// The stack up to and including a layer, or that layer alone.
    Layer { layer: Uuid, alone: bool },
    /// One layer alone, with its own edits up to and including `after`.
    /// `None` is the layer before any of its own edits.
    LayerEdit { layer: Uuid, after: Option<Uuid> },
    /// One input in gray, after every step of its own that is on: the
    /// input as the layers receive it.
    InputResult(String),
    /// One of the masks layers share, drawn in gray.
    Mask(Uuid),
    /// The mask that limits one layer or group, drawn in gray as the
    /// compositor applies it: the layer's own mask times, for a clipped
    /// layer, the mask it is clipped by.
    LayerMask(Uuid),
    /// Every layer, blended, before the Finish steps.
    Combined,
    /// The combined picture after this Finish step.
    Finish(Uuid),
    /// The picture with every step.
    Final,
}

/// One step in an input's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputStep {
    pub id: Uuid,
    /// Whether the step applies to every input that has no step of its own
    /// of the same kind. A step that is not shared is this input's own.
    pub shared: bool,
}

/// The steps that apply to one input, in the order they run: its own, and
/// the shared steps it has no own step in place of. The tree lists them
/// the other way round, the last to run on top ([`tree_rows`]).
pub fn input_steps(document: &Document, channel: &str) -> Vec<InputStep> {
    [StageKind::Linear, StageKind::Stretch]
        .into_iter()
        .flat_map(|stage| {
            let steps = &document.stage(stage).steps;
            steps.iter().filter_map(move |step| match &step.band {
                // A group's tools and deconvolutions belong to the group's
                // inputs, and so do its adjustments after the stretch. The
                // stars of a color group are a group of their own.
                Some(band)
                    if (super::flow::is_tool_step(step)
                        || step.kind.name() == super::flow_operations::DECONVOLUTION
                        || stage == StageKind::Stretch)
                        && super::is_input_group(band) =>
                {
                    let (group, _) = super::input_group_of(channel)?;
                    (group == *band).then_some(InputStep {
                        id: step.id,
                        shared: true,
                    })
                }
                // The star stretch belongs to the stars of red, green and
                // blue, and to no other input.
                None if step.kind.name() == super::flow_operations::STAR_STRETCH
                    && !["red@stars", "green@stars", "blue@stars"].contains(&channel) =>
                {
                    None
                }
                // An adjustment for every input adds to each input's own,
                // the stars and lines a tool took out among them: no
                // input's own adjustment takes its place.
                None if super::is_input_adjustment(stage, step) => Some(InputStep {
                    id: step.id,
                    shared: true,
                }),
                // So does a tool or a deconvolution for every input, which
                // runs on each input but a line ([`super::changes_input`]).
                None if super::flow::is_tool_step(step)
                    || step.kind.name() == super::flow_operations::DECONVOLUTION =>
                {
                    super::changes_input(step, channel).then_some(InputStep {
                        id: step.id,
                        shared: true,
                    })
                }
                Some(band) if band == channel => Some(InputStep {
                    id: step.id,
                    shared: false,
                }),
                Some(_) => None,
                None => {
                    let replaced = steps.iter().any(|other| {
                        other.kind.name() == step.kind.name()
                            && other.band.as_deref() == Some(channel)
                    });
                    (!replaced).then_some(InputStep {
                        id: step.id,
                        shared: true,
                    })
                }
            })
        })
        .collect()
}

impl Row {
    /// What a pane shows for this row. `alone` shows a selected layer
    /// without the layers beneath it.
    pub fn place(&self, alone: bool) -> Place {
        match self {
            Row::Input(channel) => Place::InputResult(channel.clone()),
            Row::InputGroup { first, .. } => Place::InputResult(first.clone()),
            Row::InputStack(channel) => Place::Input {
                channel: channel.clone(),
                after: None,
            },
            Row::InputStep { channel, step } => Place::Input {
                channel: channel.clone(),
                after: Some(*step),
            },
            Row::Layer(layer) => Place::Layer {
                layer: *layer,
                alone,
            },
            // An edit of one layer is judged on that layer.
            Row::LayerStep { layer, step } => Place::LayerEdit {
                layer: *layer,
                after: Some(*step),
            },
            Row::Mask(mask) => Place::Mask(*mask),
            Row::LayerMask(layer) => Place::LayerMask(*layer),
            Row::Combined => Place::Combined,
            Row::Finish(step) => Place::Finish(*step),
            Row::Final => Place::Final,
        }
    }
}

impl Place {
    /// Whether the place shows one input on its own, which is drawn in
    /// gray.
    pub fn is_input(&self) -> bool {
        matches!(self, Place::Input { .. } | Place::InputResult(_))
    }

    /// The view a canvas draws for this place. A place before an input's
    /// stretch is drawn with the view stretch, which is not saved.
    pub fn view(&self) -> View {
        let own_until = match self {
            Place::LayerEdit { layer, after } => Some(OwnUntil {
                layer: *layer,
                after: *after,
            }),
            _ => None,
        };
        let (subject, up_to) = match self {
            Place::Input {
                channel,
                after: None,
            } => (
                Subject::Channel(channel.clone()),
                UpTo::StartOf(StageKind::Linear),
            ),
            Place::Input {
                channel,
                after: Some(step),
            } => (Subject::Channel(channel.clone()), UpTo::Step(*step)),
            Place::InputResult(channel) => (
                Subject::Channel(channel.clone()),
                UpTo::EndOf(StageKind::Stretch),
            ),
            Place::Layer { layer, alone: true } | Place::LayerEdit { layer, .. } => {
                (Subject::Layer(*layer), UpTo::EndOf(StageKind::Combine))
            }
            Place::Layer {
                layer,
                alone: false,
            } => (Subject::LayersUpTo(*layer), UpTo::EndOf(StageKind::Combine)),
            Place::Mask(mask) => (Subject::Mask(*mask), UpTo::EndOf(StageKind::Stretch)),
            // A shared mask behind the layer reads its inputs stretched,
            // as a view of that mask does.
            Place::LayerMask(layer) => {
                (Subject::LayerMask(*layer), UpTo::EndOf(StageKind::Stretch))
            }
            Place::Combined => (Subject::Combined, UpTo::EndOf(StageKind::Combine)),
            Place::Finish(step) => (Subject::Combined, UpTo::Step(*step)),
            Place::Final => (Subject::Combined, UpTo::Final),
        };
        View {
            subject,
            up_to,
            stretch: DisplayStretch::Document,
            own_until,
        }
    }

    /// The place one row earlier, for a before and after comparison. A
    /// place with nothing before it returns itself.
    pub fn before(&self, document: &Document) -> Place {
        let layers = document.layers();
        let finish = &document.stage(StageKind::Finish).steps;
        match self {
            Place::Input { after: None, .. } => self.clone(),
            Place::Input {
                channel,
                after: Some(step),
            } => {
                let steps = input_steps(document, channel);
                let at = steps.iter().position(|row| row.id == *step);
                Place::Input {
                    channel: channel.clone(),
                    after: at
                        .and_then(|at| at.checked_sub(1))
                        .map(|before| steps[before].id),
                }
            }
            // Before an input's steps is its stack.
            Place::InputResult(channel) => Place::Input {
                channel: channel.clone(),
                after: None,
            },
            Place::Layer { layer, .. } => document
                .block_of(*layer)
                // Before a group is the stack beneath its members, however
                // deep they are.
                .map(|block| *block.start())
                .and_then(|at| at.checked_sub(1))
                .map_or_else(
                    || self.clone(),
                    |below| Place::Layer {
                        layer: layers[below].id,
                        // A layer alone has nothing beneath it to compare
                        // with, so the comparison is with the stack.
                        alone: false,
                    },
                ),
            Place::LayerEdit { after: None, .. } => self.clone(),
            Place::LayerEdit {
                layer,
                after: Some(step),
            } => {
                let own = layers
                    .iter()
                    .find(|other| other.id == *layer)
                    .map_or(&[][..], |layer| &layer.steps);
                Place::LayerEdit {
                    layer: *layer,
                    after: own
                        .iter()
                        .position(|other| other.id == *step)
                        .and_then(|at| at.checked_sub(1))
                        .map(|before| own[before].id),
                }
            }
            Place::Combined | Place::Mask(_) | Place::LayerMask(_) => self.clone(),
            Place::Finish(step) => finish
                .iter()
                .position(|other| other.id == *step)
                .and_then(|at| at.checked_sub(1))
                .map_or(Place::Combined, |before| Place::Finish(finish[before].id)),
            Place::Final => Place::Combined,
        }
    }

    /// What this place is of that `document` no longer has, in words: its
    /// input, its layer, its mask or its step. `None` when the document
    /// has all of them.
    ///
    /// A view cannot tell a part that is gone from one that is there: a
    /// view up to a step the document lacks applies every step
    /// ([`super::plan`]). So whoever renders a place asks this first, and
    /// does not render a place that is gone.
    pub fn gone(&self, document: &Document) -> Option<String> {
        let no_input = |channel: &str| {
            (!document.channels().iter().any(|known| known == channel))
                .then(|| format!("the picture has no input named {}", channel_label(channel)))
        };
        let layer_of = |id: &Uuid| document.layers().iter().find(|layer| layer.id == *id);
        let no_layer = || Some("its layer is no longer in the picture".to_string());
        let no_step = || Some("its step is no longer in the picture".to_string());
        match self {
            Place::Input {
                channel,
                after: None,
            }
            | Place::InputResult(channel) => no_input(channel),
            Place::Input {
                channel,
                after: Some(step),
            } => no_input(channel).or_else(|| {
                let listed = input_steps(document, channel)
                    .iter()
                    .any(|row| row.id == *step);
                if listed {
                    None
                } else if document.step(*step).is_some() {
                    Some(format!(
                        "its step is not one of {}'s steps",
                        channel_label(channel)
                    ))
                } else {
                    no_step()
                }
            }),
            Place::Layer { layer, .. } | Place::LayerMask(layer) => match layer_of(layer) {
                Some(_) => None,
                None => no_layer(),
            },
            Place::LayerEdit { layer, after } => match (layer_of(layer), after) {
                (None, _) => no_layer(),
                (Some(_), None) => None,
                (Some(owner), Some(step)) => {
                    if owner.steps.iter().any(|own| own.id == *step) {
                        None
                    } else {
                        no_step()
                    }
                }
            },
            Place::Mask(mask) => match document.mask(*mask) {
                Some(_) => None,
                None => Some("its mask is no longer in the picture".to_string()),
            },
            Place::Finish(step) => {
                let finish = &document.stage(StageKind::Finish).steps;
                if finish.iter().any(|other| other.id == *step) {
                    None
                } else if document.layer_of_adjustment(*step).is_some() {
                    // A document that is opened holds each step on the
                    // picture in a layer: the place after it is the
                    // stack up to that layer.
                    Some(
                        "its step is on a layer of the picture, and is not a Finish step"
                            .to_string(),
                    )
                } else {
                    no_step()
                }
            }
            Place::Combined | Place::Final => None,
        }
    }

    /// Which stretch draws this place: the document's Stretch steps, the
    /// view stretch, or both. `None` for a place that draws no input, such
    /// as a mask.
    pub fn stretch_shown(&self, document: &Document) -> Option<StretchShown> {
        if matches!(self, Place::Mask(_) | Place::LayerMask(_)) {
            return None;
        }
        // Two layers of one input count once.
        let mut inputs: Vec<(String, bool)> = Vec::new();
        for channel in plan(document, &self.view()).channels {
            if !inputs.iter().any(|(name, _)| *name == channel.channel) {
                inputs.push((channel.channel, channel.stretch == PlannedStretch::Preview));
            }
        }
        let view = inputs.iter().filter(|(_, previewed)| *previewed).count();
        match (view, inputs.len()) {
            (_, 0) => None,
            (0, _) => Some(StretchShown::Document),
            (view, of) if view == of => Some(StretchShown::View),
            (view, of) => Some(StretchShown::Both { view, of }),
        }
    }

    /// A short label for the pane: what it shows, up to where, and whether
    /// the stretch is the document's or a preview.
    pub fn label(&self, document: &Document) -> String {
        let what = self.name(document);
        match self.stretch_shown(document) {
            Some(StretchShown::View | StretchShown::Both { .. }) => {
                format!("{what} · view stretch, not saved")
            }
            Some(StretchShown::Document) | None => what,
        }
    }

    /// What the pane shows and up to where, without the stretch it is
    /// drawn with: [`Self::stretch_shown`] gives that.
    pub fn name(&self, document: &Document) -> String {
        let finish = &document.stage(StageKind::Finish).steps;
        let step_name = |id: &Uuid| {
            document
                .step(*id)
                .map_or("a step that is gone", |(_, step)| step.kind.name())
                .to_string()
        };
        let layer_name = |id: &Uuid| {
            document
                .layers()
                .iter()
                .find(|layer| layer.id == *id)
                .map_or("a layer that is gone".to_string(), |layer| {
                    layer.name.clone()
                })
        };
        match self {
            Place::Input {
                channel,
                after: None,
            } => format!("{} · as stacked", channel_label(channel)),
            Place::Input {
                channel,
                after: Some(step),
            } => {
                // An input may have several steps of one name, such as two
                // stretches: the label then says which.
                let name = step_name(step);
                let alike: Vec<Uuid> = input_steps(document, channel)
                    .into_iter()
                    .map(|row| row.id)
                    .filter(|id| step_name(id) == name)
                    .collect();
                let which = alike.iter().position(|id| id == step);
                match which {
                    Some(at) if alike.len() > 1 => {
                        format!("{} · after {name} {}", channel_label(channel), at + 1)
                    }
                    _ => format!("{} · after {name}", channel_label(channel)),
                }
            }
            Place::InputResult(channel) if input_steps(document, channel).is_empty() => {
                format!("{} · as stacked, no steps", channel_label(channel))
            }
            Place::InputResult(channel) => {
                format!("{} · after its steps", channel_label(channel))
            }
            Place::Layer { layer, alone: true } => format!("{} · alone", layer_name(layer)),
            Place::Layer {
                layer,
                alone: false,
            } => format!("Layers up to {}", layer_name(layer)),
            Place::LayerEdit { layer, after: None } => {
                format!("{} · alone · before its own edits", layer_name(layer))
            }
            Place::LayerEdit {
                layer,
                after: Some(step),
            } => format!("{} · alone · after {}", layer_name(layer), step_name(step)),
            Place::Mask(mask) => format!(
                "Mask: {} · white is where it shows",
                document
                    .mask(*mask)
                    .map_or("a mask that is gone", |mask| mask.name.as_str())
            ),
            // The label says whose mask it is and what the gray stands
            // for. What the mask is made of is on its row and in its
            // controls: the label has one line beside the next pane's.
            Place::LayerMask(layer) => match super::LayerMask::of(document, *layer) {
                Some(mask) => format!("Mask: {} · {}", mask.title(), mask.legend()),
                None => format!(
                    "Mask: {} has none · it applies everywhere",
                    layer_name(layer)
                ),
            },
            // Steps on the picture are layers; a document from before them
            // may still have Finish steps.
            Place::Combined if finish.is_empty() => "Combined".to_string(),
            Place::Combined => "Combined · before Finish".to_string(),
            Place::Finish(step) => format!("Combined · after {}", step_name(step)),
            Place::Final => "Final picture".to_string(),
        }
    }
}

/// Which stretch a pane is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StretchShown {
    /// Every input drawn is drawn with the document's Stretch steps, as an
    /// export has it.
    Document,
    /// No input drawn is stretched by the document at this place: each is
    /// drawn with the view stretch, which is not saved.
    View,
    /// `view` of the `of` inputs drawn are not stretched by the document
    /// at this place and are drawn with the view stretch; the others are
    /// drawn with the document's.
    Both { view: usize, of: usize },
}

impl StretchShown {
    /// The marker's words in a pane's label.
    pub fn words(self) -> &'static str {
        match self {
            StretchShown::Document => "Document stretch",
            StretchShown::View => "View stretch",
            StretchShown::Both { .. } => "Document + view stretch",
        }
    }

    /// What the marker means, as a sentence or two.
    pub fn explained(self) -> String {
        match self {
            StretchShown::Document => "This pane is drawn with the document's Stretch steps, as an export has it.".to_string(),
            StretchShown::View => "Nothing in the document stretches what this pane shows, so it is drawn with the View stretch. The View stretch is for looking only: it is not saved or exported. Click to change it.".to_string(),
            StretchShown::Both { view, of } => format!(
                "{view} of the {of} inputs this pane shows have no Stretch step here and are drawn with the View stretch, which is not saved or exported. The others are drawn with the document's Stretch steps. Click to change the View stretch."
            ),
        }
    }
}

/// How a canvas is divided into panes.
///
/// Every split but [`Split::One`] ends with the final picture, so a person
/// always sees what an edit does to the result. The panes before it follow
/// the selected row. A person may pin any pane to a place of their own,
/// such as a stage to compare against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    /// One pane: the selected row.
    One,
    /// The selected row, and the final picture.
    #[default]
    WithPicture,
    /// The row before the selected one, the selected row, and the final
    /// picture.
    BeforeAndAfter,
    /// Before and after in one pane, with a divider a person moves: the
    /// row before the selected one on its left, the selected row on its
    /// right.
    Wipe,
}

impl Split {
    /// Every split, in the order a person is offered them.
    pub const ALL: [Split; 4] = [
        Split::WithPicture,
        Split::BeforeAndAfter,
        Split::Wipe,
        Split::One,
    ];

    /// The split's name, as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Split::One => "Selected row only",
            Split::WithPicture => "Selected row and final picture",
            Split::BeforeAndAfter => "Before, selected row and final picture",
            Split::Wipe => "Wipe between before and selected row",
        }
    }
}

/// The places a split canvas shows, left to right, while `selected` is the
/// place of the selected row. A pane is not repeated: with the final
/// picture selected, "Selected row and final picture" is one pane.
pub fn panes(split: Split, selected: &Place, document: &Document) -> Vec<Place> {
    let mut panes = match split {
        Split::One => vec![selected.clone()],
        Split::WithPicture => vec![selected.clone(), Place::Final],
        Split::BeforeAndAfter => vec![selected.before(document), selected.clone(), Place::Final],
        // A wipe is always its two sides.
        Split::Wipe => return vec![selected.before(document), selected.clone()],
    };
    panes.dedup();
    panes
}

/// A part of the tree. The parts are on screen in this order, top first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeSection {
    /// The final picture, the steps on the combined picture and the layers
    /// combined.
    Picture,
    Layers,
    Masks,
    /// The stars and the lines the tools took out of the inputs, which are
    /// listed below them.
    Stars,
    Inputs,
}

/// Which folding parts of the tree a person has open. The choice lasts
/// while the window does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeFolds {
    /// The inputs whose steps and stack are listed. An input with a row of
    /// its own selected is listed too.
    pub open_inputs: HashSet<String>,
    /// Whether a person folded the Stars part. It starts open. With a row
    /// of the part selected it is listed all the same
    /// ([`Self::stars_are_folded`]).
    pub stars_folded: bool,
}

impl TreeFolds {
    /// Opens a folded input, or folds an open one.
    pub fn toggle_input(&mut self, channel: &str) {
        if !self.open_inputs.remove(channel) {
            self.open_inputs.insert(channel.to_string());
        }
    }

    /// Whether `channel`'s steps and stack are listed while `selected` is
    /// the selected row.
    pub fn input_is_open(&self, channel: &str, selected: &Row) -> bool {
        self.open_inputs.contains(channel) || selected.input() == Some(channel)
    }

    /// Whether the Stars part is left out of the tree while `selected` is
    /// the selected row: a person folded it, and the selected row is not
    /// one of its rows. The selected row is always listed.
    pub fn stars_are_folded(&self, selected: &Row) -> bool {
        self.stars_folded && !selected.input().is_some_and(is_taken_out)
    }
}

/// Whether `channel` is the stars or the line a tool took out of an input,
/// which the tree lists in its Stars part.
fn is_taken_out(channel: &str) -> bool {
    channel.contains('@')
}

/// The group the tree nests `channel` under, by the group's band, with the
/// group's inputs the picture has: a color group, or the stars of one.
/// `None` when the picture has fewer than two of the group's inputs, as a
/// group of one would only repeat its input.
pub fn nesting_group(document: &Document, channel: &str) -> Option<(String, Vec<String>)> {
    let (band, members) = super::input_group_of(channel)?;
    let channels = document.channels();
    let present: Vec<String> = members
        .into_iter()
        .filter(|member| channels.contains(member))
        .collect();
    (present.len() >= 2).then_some((band, present))
}

/// The steps the tree lists under `channel` itself, in the order they run:
/// [`input_steps`] without the steps of the group it is nested in, which
/// the group's row lists.
pub fn own_input_steps(document: &Document, channel: &str) -> Vec<InputStep> {
    let group = nesting_group(document, channel).map(|(band, _)| band);
    input_steps(document, channel)
        .into_iter()
        .filter(|step| {
            group
                .as_deref()
                .is_none_or(|band| !is_step_of_band(document, step.id, band))
        })
        .collect()
}

/// Whether the step `id` applies to the group of inputs `band`.
fn is_step_of_band(document: &Document, id: Uuid, band: &str) -> bool {
    document
        .step(id)
        .is_some_and(|(_, step)| step.band.as_deref() == Some(band))
}

/// Pushes the rows of one input: its head and, when it is open, its steps
/// with the last to run on top and its stack. In a group, `group` is the
/// group's band, and the group's own steps are left to the group's rows.
fn push_input(
    push: &mut impl FnMut(TreeSection, Row),
    document: &Document,
    selected: &Row,
    folds: &TreeFolds,
    section: TreeSection,
    channel: &str,
    group: Option<&str>,
) {
    push(section, Row::Input(channel.to_string()));
    if !folds.input_is_open(channel, selected) {
        return;
    }
    for step in input_steps(document, channel).into_iter().rev() {
        if group.is_some_and(|band| is_step_of_band(document, step.id, band)) {
            continue;
        }
        push(
            section,
            Row::InputStep {
                channel: channel.to_string(),
                step: step.id,
            },
        );
    }
    push(section, Row::InputStack(channel.to_string()));
}

/// One row of the tree and the part it is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub section: TreeSection,
    pub row: Row,
}

impl Row {
    /// The input whose group this row is in.
    pub fn input(&self) -> Option<&str> {
        match self {
            Row::Input(channel) | Row::InputStack(channel) | Row::InputStep { channel, .. } => {
                Some(channel)
            }
            _ => None,
        }
    }
}

/// The rows of the tree in the order they are on screen, top first, with
/// the folded rows left out. A row uses everything below it:
///
/// 1. The final picture, the Finish steps with the last to run on top, and
///    the layers combined.
/// 2. The layers, the one drawn last on top, each followed by its own
///    edits with the last to run on top.
/// 3. The masks layers share, then the mask of every layer a mask limits.
/// 4. The stars and lines taken out of the inputs. Each is a group: the
///    input after its steps, its steps with the last to run on top, and
///    what the tool took out.
/// 5. The inputs, each a group likewise, with its stack at the bottom.
pub fn tree_rows(document: &Document, selected: &Row, folds: &TreeFolds) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    let mut push = |section: TreeSection, row: Row| rows.push(TreeRow { section, row });

    push(TreeSection::Picture, Row::Final);
    for step in document.stage(StageKind::Finish).steps.iter().rev() {
        push(TreeSection::Picture, Row::Finish(step.id));
    }
    push(TreeSection::Picture, Row::Combined);

    for layer in document.layers().iter().rev() {
        push(TreeSection::Layers, Row::Layer(layer.id));
        for step in layer.steps.iter().rev() {
            push(
                TreeSection::Layers,
                Row::LayerStep {
                    layer: layer.id,
                    step: step.id,
                },
            );
        }
    }

    for mask in document.masks() {
        push(TreeSection::Masks, Row::Mask(mask.id));
    }
    for mask in super::layer_masks(document) {
        push(TreeSection::Masks, Row::LayerMask(mask.layer));
    }

    let channels = document.channels();
    // The stars and lines are taken out of the inputs, so they are listed
    // above them: a row uses the rows below it.
    for section in [TreeSection::Stars, TreeSection::Inputs] {
        let taken_out = section == TreeSection::Stars;
        if taken_out && folds.stars_are_folded(selected) {
            continue;
        }
        let mut listed: HashSet<&str> = HashSet::new();
        for channel in channels
            .iter()
            .filter(|channel| is_taken_out(channel) == taken_out)
        {
            if !listed.insert(channel.as_str()) {
                continue;
            }
            let Some((band, members)) = nesting_group(document, channel) else {
                push_input(&mut push, document, selected, folds, section, channel, None);
                continue;
            };
            // A group: its head, its own steps with the last to run on
            // top, then each input of it with the steps that are its own.
            let first = members[0].clone();
            push(
                section,
                Row::InputGroup {
                    band: band.clone(),
                    first: first.clone(),
                },
            );
            // A group's step selected under another of its inputs is listed
            // under that input's name, so the selection is in the tree.
            let under = match selected {
                Row::InputStep { channel, .. } if members.contains(channel) => channel.clone(),
                _ => first.clone(),
            };
            for step in input_steps(document, &first).into_iter().rev() {
                if is_step_of_band(document, step.id, &band) {
                    push(
                        section,
                        Row::InputStep {
                            channel: under.clone(),
                            step: step.id,
                        },
                    );
                }
            }
            for member in &members {
                if let Some(member) = channels.iter().find(|known| *known == member) {
                    listed.insert(member.as_str());
                }
                push_input(
                    &mut push,
                    document,
                    selected,
                    folds,
                    section,
                    member,
                    Some(&band),
                );
            }
        }
    }
    rows
}
