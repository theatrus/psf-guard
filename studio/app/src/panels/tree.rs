//! The left pane: one tree of the whole document.
//!
//! The tree follows the layer panels of Photoshop and Affinity where they
//! agree: the top layer is listed first, each row has its own switch for
//! shown or hidden, an edit that belongs to one layer is indented under that
//! layer, and a row is moved by dragging it. An adjustment dropped on a
//! layer becomes that layer's own; dropped between layers, it changes every
//! layer beneath it.
//!
//! The whole tree reads the same way, bottom to top: a row uses everything
//! below it. The final picture is at the top, then the layers, the masks,
//! the inputs and the stars taken out of the inputs. In every group the
//! step that runs last is on top. `tree_rows` in the core gives the rows in
//! that order, and [`Studio::tree`] draws them from it. Setup is not part
//! of that order: its row is fixed at the foot of the pane.

use super::history::Maker;
use super::panes::{
    counted, is_drawn, mask_words, swatch, CONTROL, KIND_ADJUSTMENT, KIND_GROUP, KIND_LINEAR,
    KIND_STRETCHED, KIND_TOOL, PANE, QUIET, SELECTED, TEXT,
};
use super::Studio;
use crate::studio_model::InputName;
use crate::studio_model::{
    input_steps, palettes_for, tree_rows, LayerRecord, LayerSource, Row, StageKind, StepKind,
    StepRecord, TreeRow, TreeSection,
};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, DragMoveEvent, SharedString, Window};
use uuid::Uuid;

/// One item of a row's menu: its words, its element id, and what a click
/// on it does.
type MenuItem = (String, &'static str, Box<dyn Fn(&mut Studio)>);

/// A layer being dragged in the tree.
struct DragLayer(Uuid);
/// One layer's own edit being dragged in the tree.
struct DragStep(Uuid);
/// An input's step being dragged in the tree, among that input's steps.
struct DragInputStep {
    step: Uuid,
    channel: String,
}

/// The adjustments an input takes after its stretch: every step a layer
/// takes, in the order the layers' menu lists them. Each layer that shows
/// the input draws them first among its own steps, so a step that works on
/// color works on the layer's color.
fn input_adjustments() -> Vec<&'static str> {
    crate::studio_model::addable_picture_steps()
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// What follows the pointer while a row is dragged.
struct DragLabel(SharedString);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(SELECTED))
            .text_color(rgb(TEXT))
            .text_sm()
            .child(self.0.clone())
    }
}

/// Where a dragged layer would go, relative to the row the pointer is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropPlace {
    /// Just above the row.
    Above,
    /// Just below it.
    Below,
    /// Into the row: a group's member, or a layer's own adjustment.
    Into,
}

/// The color of the line that marks the gap a dragged layer would go to.
const DROP_LINE: u32 = 0x7fb6ff;
/// From a row's edge to the middle of the gap beside it.
const GAP_TO_ROW: f32 = 8.0;

/// The color of the mark on a layer whose own work is not done yet.
const UPDATING: u32 = 0xe0a030;

/// Why a layer does not show the document yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    /// Work of its own is still to do.
    Own,
    /// It is drawn from a layer whose work is still to do.
    Beneath,
}

impl Pending {
    /// What the layer's row says.
    fn words(self) -> &'static str {
        match self {
            Pending::Own => "updating",
            Pending::Beneath => "waiting on a layer beneath",
        }
    }
}

/// The layers that do not show the document yet
/// ([`Studio::layers_updating`]).
struct Updating {
    own: std::collections::HashSet<Uuid>,
    beneath: std::collections::HashSet<Uuid>,
}

impl Updating {
    fn of(&self, layer: Uuid) -> Option<Pending> {
        if self.own.contains(&layer) {
            Some(Pending::Own)
        } else if self.beneath.contains(&layer) {
            Some(Pending::Beneath)
        } else {
            None
        }
    }
}

/// What a file added to a picture from files is
/// ([`Studio::add_input_file`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AddedFile {
    /// A channel's stack: a new input.
    Stack,
    /// The stars of one of the picture's stacks, removed in another
    /// program.
    Stars,
    /// One of the picture's channels stacked on a comet.
    Comet,
}

/// Where a step's row is in the tree, and what it offers
/// ([`Studio::step_row`]).
struct StepRowAt {
    /// The kind of row, for its element ids, and its number among them.
    key: (&'static str, usize),
    /// The row a click selects.
    row: Row,
    indent: f32,
    /// Whether the step runs on others as well as the row above it: it
    /// gets the mark of a shared step.
    shared: bool,
    /// Whether the row has its on and off switch and its menu, opened with
    /// the right mouse button. A shadow has neither and is drawn dim.
    controls: bool,
}

/// How far a row that belongs to the row above it is indented.
const CHILD_INDENT: f32 = 22.0;

impl Studio {
    /// A row of the tree. A click selects it.
    fn tree_row(
        &self,
        id: impl Into<gpui::ElementId>,
        row: Row,
        indent: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let selected = self.selected == row;
        // What the row is shows as a colored edge and a faint tint.
        let kind = self.row_kind(&row);
        let background = match (selected, kind) {
            (true, _) => SELECTED,
            (false, Some(kind)) => mix_color(CONTROL, kind, 0.12),
            (false, None) => CONTROL,
        };
        div()
            .id(id)
            .pl(px(8.0 + indent))
            .pr_2()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_2()
            .bg(rgb(background))
            .when_some(kind, |row, kind| row.border_l_2().border_color(rgb(kind)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select(row.clone());
                cx.notify();
            }))
    }

    /// What kind of row `row` is, by its color: an input's linear step or
    /// its stack, an input's step after its stretch, a processing tool, an
    /// adjustment, or a group. `None` for an input, a layer that shows one,
    /// and the picture's rows.
    fn row_kind(&self, row: &Row) -> Option<u32> {
        let step_kind = |step: &StepRecord, stage: StageKind| {
            if crate::studio_model::is_tool_step(step) {
                KIND_TOOL
            } else if matches!(step.kind, StepKind::Heal { .. }) {
                if stage == StageKind::Linear {
                    KIND_LINEAR
                } else {
                    KIND_ADJUSTMENT
                }
            } else {
                match stage {
                    StageKind::Linear | StageKind::Sources => KIND_LINEAR,
                    StageKind::Stretch => {
                        let name = step.kind.name();
                        if name == crate::studio_model::flow_operations::STRETCH
                            || name == crate::studio_model::flow_operations::STAR_STRETCH
                        {
                            KIND_STRETCHED
                        } else {
                            KIND_ADJUSTMENT
                        }
                    }
                    _ => KIND_ADJUSTMENT,
                }
            }
        };
        match row {
            Row::InputStack(_) => Some(KIND_LINEAR),
            Row::InputStep { step, .. } => {
                let (stage, step) = self.document.step(*step)?;
                Some(step_kind(step, stage))
            }
            Row::LayerStep { step, .. } => {
                let (_, step) = self.document.step(*step)?;
                Some(step_kind(step, StageKind::Combine))
            }
            Row::Layer(id) => match &self.layer(*id)?.source {
                LayerSource::Group => Some(KIND_GROUP),
                LayerSource::Adjust { step } => Some(step_kind(step, StageKind::Combine)),
                _ => None,
            },
            _ => None,
        }
    }

    /// A step's row, wherever the step is kept: a step of an input, a
    /// layer's own step, or the shadow of a step drawn on a group of
    /// layers. The mark says whether the step is the row above's alone
    /// or runs on others as well; `words` is the line under its name
    /// ([`StepRowAt`]).
    fn step_row(
        &self,
        at: StepRowAt,
        step: &StepRecord,
        words: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let StepRowAt {
            key: (kind, key),
            row,
            indent,
            shared,
            controls,
        } = at;
        let (id, enabled) = (step.id, step.enabled);
        let switch = match kind {
            "input-step" => "input-step-on",
            _ => "layer-step-on",
        };
        self.tree_row((kind, key), row.clone(), indent, cx)
            .when(!controls, |row| row.opacity(0.55))
            .child(if shared {
                Self::linked_mark()
            } else {
                Self::child_mark()
            })
            .child(Self::named(step.kind.name().to_string(), words))
            .when(controls, |element| {
                element
                    .child(Self::switch(
                        (switch, key),
                        enabled,
                        ("on", "off"),
                        cx,
                        move |this| {
                            this.document.set_step_enabled(id, !enabled);
                        },
                    ))
                    .on_mouse_down(gpui::MouseButton::Right, self.opens_step_menu(row, cx))
            })
    }

    /// The mark in front of a row that belongs to the row above it.
    fn child_mark() -> gpui::Div {
        div().text_color(rgb(QUIET)).child("↳")
    }

    /// The mark in front of a step that runs on other inputs as well: a
    /// step of a group or of every input, which each of them lists.
    fn linked_mark() -> gpui::Div {
        div().text_color(rgb(QUIET)).child("⇉")
    }

    /// A row's name, with a quiet line under it that says what the row
    /// applies to.
    pub(super) fn named(
        name: impl Into<SharedString>,
        applies_to: impl Into<SharedString>,
    ) -> gpui::Div {
        div()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(div().truncate().child(name.into()))
            .child(Self::note(applies_to).truncate())
    }

    /// The switch at the end of a row: shown or hidden, on or off.
    fn switch(
        id: impl Into<gpui::ElementId>,
        on: bool,
        words: (&'static str, &'static str),
        cx: &mut Context<Self>,
        flip: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        Self::act(if on { words.0 } else { words.1 }, id, false, cx, flip)
            .text_xs()
            .text_color(rgb(if on { TEXT } else { QUIET }))
    }

    /// The eye at the end of a row that can be shown or hidden: open while
    /// `shown`, with a line through it otherwise. `what` is the row's name
    /// for its tooltip.
    fn eye(
        id: impl Into<gpui::ElementId>,
        shown: bool,
        what: &str,
        cx: &mut Context<Self>,
        flip: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let name = if shown {
            format!("Hide {what}")
        } else {
            format!("Show {what}")
        };
        div()
            .id(id)
            .flex_none()
            .w(px(24.0))
            .h(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .role(gpui::Role::Button)
            .aria_label(name.clone())
            .hover(|button| button.bg(rgb(PANE)))
            .child(
                super::top_bar::icon(
                    if shown {
                        super::icons::EYE
                    } else {
                        super::icons::EYE_OFF
                    },
                    if shown { TEXT } else { QUIET },
                )
                .size(px(15.0)),
            )
            .tooltip(super::top_bar::tip(
                name,
                if shown {
                    "Stays in the document"
                } else {
                    "Draws it again"
                },
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_menu = None;
                flip(this);
                this.refresh_canvas();
                cx.stop_propagation();
                cx.notify();
            }))
    }

    /// What a step's row says under its name.
    fn step_words(&self, stage: StageKind, step: &StepRecord, applies_to: String) -> String {
        let mut words = vec![applies_to];
        words.extend(mask_words(&self.document, &step.mask));
        if !is_drawn(stage, step, &self.band_info) {
            words.push("recorded, not drawn yet".to_string());
        }
        words.join(" · ")
    }

    // ---- inputs ---------------------------------------------------------

    /// The head of an input's group: the input as the layers receive it,
    /// with the mark that folds its steps and its stack away.
    fn input_row(&self, channel: &str, to_run: &[String], cx: &mut Context<Self>) -> AnyElement {
        let index = self.channel_index(channel);
        let steps = input_steps(&self.document, channel).len();
        // An input's steps are folded away until a person opens them or
        // selects one, so the layers stay in sight.
        let folded = !self.folds.input_is_open(channel, &self.selected);
        let fold = {
            let channel = channel.to_string();
            div()
                .id(("fold", index))
                .w(px(14.0))
                .text_color(rgb(QUIET))
                .child(if folded { "▸" } else { "▾" })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.folds.toggle_input(&channel);
                    cx.stop_propagation();
                    cx.notify();
                }))
        };
        let mut words = match self.goes_to(channel) {
            Some(goes) => format!("{} {goes}", counted(steps, "step")),
            None => format!("{} · not used", counted(steps, "step")),
        };
        // Its tools changed since the store was prepared.
        if to_run.iter().any(|input| input == channel) {
            words.push_str(" · tools not run");
        }
        let row = Row::Input(channel.to_string());
        let depth = row.depth(&self.document);
        let indent = depth as f32 * CHILD_INDENT;
        self.tree_row(("input", index), row, indent, cx)
            .when(depth > 0, |row| row.child(Self::child_mark()))
            .child(fold)
            .child(Self::named(self.document.input_label(channel), words))
            .into_any_element()
    }

    /// The head of a group of inputs: its inputs' names, and how many inputs
    /// and steps of its own it has. The group's steps and inputs are nested
    /// under it.
    fn input_group_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let Row::InputGroup { first, .. } = row else {
            return div().into_any_element();
        };
        self.tree_row(
            ("input-group", self.channel_index(first)),
            row.clone(),
            0.0,
            cx,
        )
        .child(Self::named(
            row.name(&self.document).unwrap_or_default(),
            row.words(&self.document),
        ))
        .into_any_element()
    }

    /// Where `channel` is among the document's inputs, for its rows' ids.
    fn channel_index(&self, channel: &str) -> usize {
        self.document
            .channels()
            .iter()
            .position(|own| own == channel)
            .unwrap_or(0)
    }

    /// One step of an input, in its group.
    fn input_step_row(
        &self,
        channel: &str,
        id: Uuid,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (stage, step) = self.document.step(id)?;
        let listed = input_steps(&self.document, channel);
        let at = listed.iter().position(|listed| listed.id == id)?;
        // What it applies to, and which stretch a Stretch step is: the
        // core crate's words, which PSF Guard's web page shows too.
        let applies_to = crate::studio_model::input_step_applies_to(&self.document, channel, step);
        let row = Row::InputStep {
            channel: channel.to_string(),
            step: id,
        };
        // Under its group or under its input, by what it applies to.
        let indent = row.depth(&self.document) as f32 * CHILD_INDENT;
        let key = self.channel_index(channel) * 64 + at;
        let label: SharedString = step.kind.name().to_string().into();
        let own = channel.to_string();
        let target = channel.to_string();
        let drop = self.input_step_drop(channel, id);
        Some(
            self.step_row(
                StepRowAt {
                    key: ("input-step", key),
                    row,
                    indent,
                    shared: listed[at].shared,
                    controls: true,
                },
                step,
                self.step_words(stage, step, applies_to),
                cx,
            )
            // Dragged beside another step of the same input, it goes in
            // the gap above or below that step's row, by the half of the
            // row the pointer is over; a line marks the gap.
            .on_drag(
                DragInputStep {
                    step: id,
                    channel: own,
                },
                move |_, _, _, cx| cx.new(|_| DragLabel(label.clone())),
            )
            .relative()
            .when_some(drop, |row, place| row.child(Self::drop_line(place)))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DragInputStep>, _, cx| {
                    let position = event.event.position;
                    let over = event.bounds.contains(&position).then(|| {
                        (
                            id,
                            position.y > event.bounds.center().y,
                            event.drag(cx).step,
                        )
                    });
                    this.mark_drop(id, over, cx);
                }),
            )
            .on_drop(cx.listener(move |this, dragged: &DragInputStep, _, cx| {
                // Below the row is before `id` in the order the steps run.
                let after = !this
                    .drop_lower
                    .take()
                    .is_some_and(|(over, lower)| over == id && lower);
                this.drop_dragged = None;
                if dragged.channel == target
                    && crate::studio_model::move_input_step_beside(
                        &mut this.document,
                        dragged.step,
                        &target,
                        id,
                        after,
                    )
                {
                    this.selected = Row::InputStep {
                        channel: target.clone(),
                        step: dragged.step,
                    };
                    this.refresh_canvas();
                }
                cx.notify();
            }))
            .into_any_element(),
        )
    }

    /// The bottom row of an input's group: the input before any step. It
    /// has no switch and is not moved or removed: every step of the group
    /// starts from it.
    fn input_stack_row(&self, channel: &str, cx: &mut Context<Self>) -> AnyElement {
        let row = Row::InputStack(channel.to_string());
        let indent = row.depth(&self.document) as f32 * CHILD_INDENT;
        self.tree_row(
            ("input-stack", self.channel_index(channel)),
            row.clone(),
            indent,
            cx,
        )
        .child(Self::child_mark())
        .child(Self::named(
            row.name(&self.document).unwrap_or_default(),
            row.words(&self.document),
        ))
        .into_any_element()
    }

    /// The rows of the inputs, or of the stars and lines the tools took out
    /// of them, as `rows` lists them.
    fn input_rows(
        &self,
        rows: &[TreeRow],
        section: TreeSection,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let to_run = self.inputs_to_run();
        rows.iter()
            .filter(|listed| listed.section == section)
            .filter_map(|listed| match &listed.row {
                Row::Input(channel) => Some(self.input_row(channel, &to_run, cx)),
                Row::InputStep { channel, step } => self.input_step_row(channel, *step, cx),
                Row::InputStack(channel) => Some(self.input_stack_row(channel, cx)),
                Row::InputGroup { .. } => Some(self.input_group_row(&listed.row, cx)),
                _ => None,
            })
            .collect()
    }

    // ---- layers ---------------------------------------------------------

    /// A layer dropped on another layer.
    ///
    /// - An adjustment dropped on a layer or a group becomes that layer's
    ///   or that group's own.
    /// - Any other layer dropped on a group joins the group, on top.
    /// - Any other layer dropped on a layer moves to just above it, or just
    ///   below it when dropped on the row's lower half, in the same group as
    ///   it: so a layer moves anywhere within its part.
    fn drop_layer_on(&mut self, dragged: Uuid, target: Uuid) {
        let lower = self
            .drop_lower
            .take()
            .is_some_and(|(over, lower)| over == target && lower);
        if dragged == target {
            return;
        }
        let source = |studio: &Self, id: Uuid| studio.layer(id).map(|layer| layer.source.clone());
        let is_adjustment = source(self, dragged).is_some_and(|source| source.is_adjustment());
        let target_source = source(self, target);
        let onto_adjustment = target_source
            .as_ref()
            .is_some_and(LayerSource::is_adjustment);
        // An adjustment a layer can have as its own becomes that layer's;
        // any other moves like a layer.
        if is_adjustment
            && !onto_adjustment
            && let Ok(step) = self.document.attach_adjustment(dragged, target)
        {
            self.selected = Row::LayerStep {
                layer: target,
                step,
            };
            return;
        }
        let layers = self.document.layers();
        let Some(at) = layers.iter().position(|layer| layer.id == target) else {
            return;
        };
        // A group dropped on a group joins it, on top, and anywhere else
        // goes as a layer would; the document refuses a group inside itself
        // or deeper than groups go.
        let (position, group) = if target_source == Some(LayerSource::Group) {
            (at, Some(target))
        } else if lower {
            (at, layers[at].group)
        } else {
            (at + 1, layers[at].group)
        };
        self.document.place_layer(dragged, position, group);
        self.selected = Row::Layer(dragged);
    }

    /// One layer's own edit dropped on another layer or group: it becomes
    /// that one's.
    fn drop_step_on(&mut self, step: Uuid, target: Uuid) {
        let takes_edits = self
            .layer(target)
            .is_some_and(|layer| !layer.source.is_adjustment());
        if !takes_edits || self.document.layer_of_step(step) == Some(target) {
            return;
        }
        if let Ok(row) =
            self.document
                .set_step_target(step, None, &crate::studio_model::StepTarget::Own(target))
        {
            self.selected = row;
        }
    }

    /// One layer's own adjustment dropped between layers: it becomes a
    /// layer of the stack there, and changes every layer beneath it, or
    /// every member beneath it when the place is inside a group.
    fn drop_step_between(&mut self, step: Uuid, position: usize, group: Option<Uuid>) {
        let owner = self.document.layer_of_step(step).and_then(|owner| {
            self.document
                .layers()
                .iter()
                .position(|layer| layer.id == owner)
        });
        let (Some(owner), Ok(layer)) = (owner, self.document.detach_adjustment(step)) else {
            return;
        };
        // The new layer went in right above its owner, which moved every
        // position above the owner up by one.
        let position = if position > owner {
            position + 1
        } else {
            position
        };
        self.document.place_layer(layer, position, group);
        self.selected = Row::Layer(layer);
    }

    /// Where the layer being dragged would go if dropped on the row of
    /// `target`, while the pointer is over that row: into it (an adjustment
    /// becomes the layer's own, anything joins a group), or beside it,
    /// above or below by the half of the row the pointer is over.
    fn drop_place(&self, target: Uuid) -> Option<DropPlace> {
        let (over, lower) = self.drop_lower?;
        let dragged = self.drop_dragged?;
        if over != target || dragged == target {
            return None;
        }
        let source = |id: Uuid| self.layer(id).map(|layer| layer.source.clone());
        let onto = source(target)?;
        let adjustment = source(dragged).is_some_and(|source| source.is_adjustment());
        Some(
            if onto == LayerSource::Group || (adjustment && !onto.is_adjustment()) {
                DropPlace::Into
            } else if lower {
                DropPlace::Below
            } else {
                DropPlace::Above
            },
        )
    }

    /// Where the input step being dragged would go if dropped on the row of
    /// `target`, a step of `channel`, while the pointer is over that row:
    /// above it or below it by the half of the row the pointer is over.
    /// `None` when the drop would be refused or would change nothing.
    fn input_step_drop(&self, channel: &str, target: Uuid) -> Option<DropPlace> {
        let (over, lower) = self.drop_lower?;
        let dragged = self.drop_dragged?;
        if over != target {
            return None;
        }
        // Above the row is after `target` in the order the steps run.
        crate::studio_model::input_step_drop_index(&self.document, dragged, channel, target, !lower)
            .map(|_| {
                if lower {
                    DropPlace::Below
                } else {
                    DropPlace::Above
                }
            })
    }

    /// The line in the gap above or below a row that marks where a dragged
    /// row would go, as a child of that row (which must be `relative`).
    fn drop_line(place: DropPlace) -> gpui::Div {
        let line = div()
            .absolute()
            .left_0()
            .right_0()
            .h(px(2.0))
            .rounded_sm()
            .bg(rgb(DROP_LINE));
        // In the middle of the gap between two rows.
        if place == DropPlace::Below {
            line.bottom(px(-GAP_TO_ROW))
        } else {
            line.top(px(-GAP_TO_ROW))
        }
    }

    /// Records the row `row` the pointer is over during a drag, as `over`
    /// gives it: the row, whether the pointer is over its lower half, and
    /// what is dragged. `None` takes the mark away once the pointer leaves
    /// the row that has it.
    fn mark_drop(&mut self, row: Uuid, over: Option<(Uuid, bool, Uuid)>, cx: &mut Context<Self>) {
        let was = self.drop_lower.zip(self.drop_dragged);
        let now = match over {
            Some((id, lower, dragged)) => Some(((id, lower), dragged)),
            None if self.drop_lower.is_some_and(|(marked, _)| marked == row) => None,
            None => was,
        };
        if now != was {
            self.drop_lower = now.map(|(row, _)| row);
            self.drop_dragged = now.map(|(_, dragged)| dragged);
            cx.notify();
        }
    }

    /// The menu a right click on a layer's row opens, at the pointer: what
    /// can be done with that layer without finding it in the inspector. A
    /// click anywhere else, or Escape, closes it.
    pub(super) fn layer_menu_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, at) = self.layer_menu?;
        let layer = self.layer(id)?;
        let is_group = layer.source == LayerSource::Group;
        let visible = layer.visible;
        let item = |label: &'static str,
                    key: &'static str,
                    cx: &mut Context<Self>,
                    action: Box<dyn Fn(&mut Self)>| {
            div()
                .id(key)
                .px_3()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .whitespace_nowrap()
                .role(gpui::Role::MenuItem)
                .hover(|item| item.bg(rgb(SELECTED)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.layer_menu = None;
                    action(this);
                    this.refresh_canvas();
                    cx.stop_propagation();
                    cx.notify();
                }))
        };
        let mut menu = div()
            .id("layer-menu")
            .absolute()
            .left(at.x)
            .top(at.y)
            .min_w(px(160.0))
            .flex()
            .flex_col()
            .p_1()
            .rounded_md()
            .bg(rgb(PANE))
            .border_1()
            .border_color(rgb(CONTROL))
            .shadow_lg()
            .role(gpui::Role::Menu)
            .aria_label(format!("{}: layer menu", layer.name))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(item(
                if visible { "Hide" } else { "Show" },
                "layer-menu-shown",
                cx,
                Box::new(move |this| {
                    if let Some(layer) = this.document.layer_mut(id) {
                        layer.visible = !layer.visible;
                    }
                }),
            ))
            .child(item(
                "Move up",
                "layer-menu-up",
                cx,
                Box::new(move |this| {
                    this.document.step_layer(id, true);
                }),
            ))
            .child(item(
                "Move down",
                "layer-menu-down",
                cx,
                Box::new(move |this| {
                    this.document.step_layer(id, false);
                }),
            ))
            .child(div().my_1().h(px(1.0)).bg(rgb(CONTROL)));
        menu = if is_group {
            menu.child(item(
                "Ungroup",
                "layer-menu-ungroup",
                cx,
                Box::new(move |this| {
                    this.document.ungroup(id);
                    this.selected = Row::Final;
                }),
            ))
            .child(item(
                "Delete group and its layers",
                "layer-menu-delete",
                cx,
                Box::new(move |this| this.remove_part(id)),
            ))
        } else {
            menu.child(item(
                "Remove",
                "layer-menu-remove",
                cx,
                Box::new(move |this| {
                    this.document.remove_layer(id);
                    this.selected = Row::Final;
                }),
            ))
        };
        Some(
            // Over everything: a press anywhere but the menu closes it.
            div()
                .id("layer-menu-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.layer_menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.layer_menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(menu)
                .into_any_element(),
        )
    }

    /// Adds a copy of a mask and selects it.
    pub(super) fn duplicate_mask(&mut self, id: Uuid) {
        let Some(mut copy) = self.document.mask(id).cloned() else {
            return;
        };
        copy.id = Uuid::new_v4();
        copy.name = format!("{} copy", copy.name);
        self.selected = Row::Mask(self.document.add_mask(copy));
    }

    /// The menu of a mask's row: its label, and each item's words, id and
    /// action. `None` for a row that is not a mask's.
    ///
    /// A computed mask is duplicated or removed. A mask that layers use is
    /// not removed from the menu: the bar under the inspector then asks, and
    /// lists those layers. A layer's mask row switches the layer
    /// between a computed mask and its inverse, takes the layer out from
    /// behind its mask, or selects the layer.
    fn mask_menu(&self, row: &Row) -> Option<(String, Vec<MenuItem>)> {
        use crate::studio_model::MaskRecord;
        let mut items: Vec<MenuItem> = Vec::new();
        match row {
            Row::Mask(id) => {
                let id = *id;
                let mask = self.document.mask(id)?;
                let used = self.document.layers_using_mask(id).count() > 0;
                items.push((
                    "Duplicate".to_string(),
                    "mask-menu-duplicate",
                    Box::new(move |this| {
                        this.duplicate_mask(id);
                    }),
                ));
                items.push((
                    if used {
                        "Remove mask…"
                    } else {
                        "Remove mask"
                    }
                    .to_string(),
                    "mask-menu-remove",
                    Box::new(move |this| {
                        if used {
                            this.select(Row::Mask(id));
                            this.confirm_remove = Some(id);
                        } else {
                            this.document.remove_mask(id);
                            this.selected = Row::Final;
                        }
                    }),
                ));
                Some((format!("{}: mask menu", mask.name), items))
            }
            Row::LayerMask(layer) => {
                let layer = *layer;
                let record = self.document.layers().iter().find(|own| own.id == layer)?;
                if let Some(MaskRecord::Shared { mask, inverted }) = &record.mask {
                    let (mask, inverted) = (*mask, *inverted);
                    items.push((
                        if inverted {
                            "Use the mask (strong)"
                        } else {
                            "Use the inverse (weak)"
                        }
                        .to_string(),
                        "mask-menu-invert",
                        Box::new(move |this| {
                            this.document
                                .set_layer_shared_mask(layer, Some((mask, !inverted)));
                        }),
                    ));
                    items.push((
                        "Edit mask".to_string(),
                        "mask-menu-edit",
                        Box::new(move |this| this.selected = Row::Mask(mask)),
                    ));
                }
                if record.mask.is_some() {
                    items.push((
                        "Remove mask".to_string(),
                        "mask-menu-unmask",
                        Box::new(move |this| {
                            if let Some(own) = this.document.layer_mut(layer) {
                                own.mask = None;
                            }
                            this.selected = Row::Layer(layer);
                        }),
                    ));
                }
                items.push((
                    "Select layer".to_string(),
                    "mask-menu-layer",
                    Box::new(move |this| this.selected = Row::Layer(layer)),
                ));
                Some((format!("{}: mask menu", record.name), items))
            }
            _ => None,
        }
    }

    /// What a right click on a step's or a mask's row does: selects the row and opens
    /// the row's menu at the pointer.
    fn opens_step_menu(
        &self,
        row: Row,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
            this.select(row.clone());
            this.layer_menu = None;
            this.step_menu = Some((row.clone(), event.position));
            this.refresh_canvas();
            cx.stop_propagation();
            cx.notify();
        })
    }

    /// The menu a right click on a step's or a mask's row opens, at the
    /// pointer: what can be done with the step or the mask where it is. A press anywhere else, or
    /// Escape, closes it.
    pub(super) fn step_menu_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (row, at) = self.step_menu.clone()?;
        let item = |label: String,
                    key: &'static str,
                    cx: &mut Context<Self>,
                    action: Box<dyn Fn(&mut Self)>| {
            div()
                .id(key)
                .px_3()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .whitespace_nowrap()
                .role(gpui::Role::MenuItem)
                .hover(|item| item.bg(rgb(SELECTED)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.step_menu = None;
                    action(this);
                    this.refresh_canvas();
                    cx.stop_propagation();
                    cx.notify();
                }))
        };
        let shell = |label: String| {
            div()
                .id("step-menu")
                .absolute()
                .left(at.x)
                .top(at.y)
                .min_w(px(180.0))
                .flex()
                .flex_col()
                .p_1()
                .rounded_md()
                .bg(rgb(PANE))
                .border_1()
                .border_color(rgb(CONTROL))
                .shadow_lg()
                .role(gpui::Role::Menu)
                .aria_label(label)
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let menu = if let Some((label, items)) = self.mask_menu(&row) {
            // A mask's row: what can be done with the mask.
            let mut menu = shell(label);
            for (label, key, action) in items {
                menu = menu.child(item(label, key, cx, action));
            }
            menu
        } else {
            let id = match &row {
                Row::InputStep { step, .. } | Row::LayerStep { step, .. } => *step,
                _ => return None,
            };
            let (stage, step) = self.document.step(id)?;
            let (enabled, masked) = (step.enabled, step.mask.is_some());
            let name = step.kind.name().to_string();
            let mut menu = shell(format!("{name}: step menu")).child(item(
                if enabled { "Turn off" } else { "Turn on" }.to_string(),
                "step-menu-on",
                cx,
                Box::new(move |this| {
                    this.document.set_step_enabled(id, !enabled);
                }),
            ));
            if masked {
                menu = menu.child(item(
                    "Remove mask".to_string(),
                    "step-menu-unmask",
                    cx,
                    Box::new(move |this| {
                        this.document.clear_step_mask(id);
                    }),
                ));
            }
            // An input's steps move among the input's own, in run order.
            if let Row::InputStep { channel, .. } = &row {
                for (label, key, later) in [
                    ("Move up", "step-menu-later", true),
                    ("Move down", "step-menu-earlier", false),
                ] {
                    let channel = channel.clone();
                    menu = menu.child(item(
                        label.to_string(),
                        key,
                        cx,
                        Box::new(move |this| {
                            crate::studio_model::move_linear_step(
                                &mut this.document,
                                id,
                                &channel,
                                later,
                            );
                        }),
                    ));
                }
            }
            // Where the step applies: the same choices as the inspector's
            // Applies to, the one in use left out.
            let listed_under = match &row {
                Row::InputStep { channel, .. } => Some(channel.clone()),
                _ => None,
            };
            if let Some(choices) = self.scope_choices(id, listed_under.as_deref()) {
                for choice in choices.choices.into_iter().filter(|choice| !choice.on) {
                    let scope = choice.scope;
                    // "Apply to every input", but "Apply to R only".
                    let label = match choice.label.split_once(' ') {
                        Some((first, rest))
                            if ["All", "Every", "Everything", "Beneath"].contains(&first) =>
                        {
                            format!("Apply to {} {rest}", first.to_lowercase())
                        }
                        _ => format!("Apply to {}", choice.label),
                    };
                    menu = menu.child(item(
                        label,
                        choice.id,
                        cx,
                        Box::new(move |this| this.choose_scope(id, &scope)),
                    ));
                }
            }
            let duplicate = {
                let row = row.clone();
                move |this: &mut Self| {
                    let Some((stage, step)) = this.document.step(id) else {
                        return;
                    };
                    let mut copy = step.clone();
                    copy.id = Uuid::new_v4();
                    let copied = copy.id;
                    let done = match &row {
                        Row::LayerStep { layer, .. } => {
                            this.document.insert_layer_step(*layer, copy).is_ok()
                        }
                        _ => {
                            let at = this
                                .document
                                .stage(stage)
                                .steps
                                .iter()
                                .position(|other| other.id == id)
                                .map_or(usize::MAX, |at| at + 1);
                            this.document.insert_step(stage, at, copy).is_ok()
                        }
                    };
                    if done {
                        this.selected = match &row {
                            Row::InputStep { channel, .. } => Row::InputStep {
                                channel: channel.clone(),
                                step: copied,
                            },
                            Row::LayerStep { layer, .. } => Row::LayerStep {
                                layer: *layer,
                                step: copied,
                            },
                            other => other.clone(),
                        };
                    }
                }
            };
            let parent = match &row {
                Row::InputStep { channel, .. } => Row::Input(channel.clone()),
                Row::LayerStep { layer, .. } => Row::Layer(*layer),
                _ => Row::Final,
            };
            let _ = stage;
            menu = menu
                .child(div().my_1().h(px(1.0)).bg(rgb(CONTROL)))
                .child(item(
                    "Duplicate".to_string(),
                    "step-menu-duplicate",
                    cx,
                    Box::new(duplicate),
                ))
                .child(item(
                    "Remove".to_string(),
                    "step-menu-remove",
                    cx,
                    Box::new(move |this| {
                        this.document.remove_step(id);
                        this.selected = parent.clone();
                    }),
                ));
            menu
        };
        Some(
            // Over everything: a press anywhere but the menu closes it.
            div()
                .id("step-menu-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.step_menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.step_menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(menu)
                .into_any_element(),
        )
    }

    /// The gap between two layers, where a dragged row can be dropped. A
    /// gap inside a group makes what is dropped a member of the group.
    fn drop_slot(
        &self,
        position: usize,
        group: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Indented as the group's members are: once for each group it is
        // inside.
        let depth = group.map_or(0, |group| self.document.ancestors(group).len() + 1);
        div()
            .id(("slot", position * 8 + depth))
            .ml(px(depth as f32 * CHILD_INDENT))
            .h(px(10.0))
            .rounded_sm()
            .drag_over::<DragLayer>(|style, _, _, _| style.bg(rgb(SELECTED)))
            .drag_over::<DragStep>(|style, _, _, _| style.bg(rgb(SELECTED)))
            .on_drop(cx.listener(move |this, dragged: &DragLayer, _, cx| {
                this.document.place_layer(dragged.0, position, group);
                this.selected = Row::Layer(dragged.0);
                this.refresh_canvas();
                cx.notify();
            }))
            .on_drop(cx.listener(move |this, dragged: &DragStep, _, cx| {
                this.drop_step_between(dragged.0, position, group);
                this.refresh_canvas();
                cx.notify();
            }))
            .into_any_element()
    }

    fn layer_row(
        &self,
        index: usize,
        layer: &LayerRecord,
        updating: &Updating,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The steps a dragged step must not light this row for.
        let own_steps: Vec<Uuid> = layer.steps.iter().map(|step| step.id).collect();
        let takes_steps = !layer.source.is_adjustment();
        let id = layer.id;
        let visible = layer.visible;
        let is_adjustment = layer.source.is_adjustment();
        let is_group = layer.source == LayerSource::Group;
        // The core crate's words, which PSF Guard's web page shows too.
        let mut words = crate::studio_model::layer_words(&self.document, layer);
        // A layer whose own work is not done yet, or that is drawn from
        // one beneath it that is not, says so and is marked: what it shows
        // is not the document's yet.
        let pending = updating.of(id);
        if let Some(why) = pending {
            words = format!("{words} · {}", why.words());
        }
        let name = layer.name.clone();
        let label: SharedString = name.clone().into();
        // A member is indented once for each group it is in.
        let indent = self.document.ancestors(id).len() as f32 * CHILD_INDENT;
        let drop = self.drop_place(id);
        self.tree_row(("layer", index), Row::Layer(id), indent, cx)
            .when(layer.source.shows_pixels(), |row| {
                row.child(
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded_sm()
                        .bg(swatch(
                            layer.color.unwrap_or([0.6; 3]),
                            if visible { 1.0 } else { 0.25 },
                        )),
                )
            })
            .when(is_adjustment, |row| {
                row.child(div().w(px(14.0)).text_color(rgb(QUIET)).child("◐"))
            })
            .when(is_group, |row| {
                row.child(div().w(px(14.0)).text_color(rgb(QUIET)).child("▾"))
            })
            .child(Self::named(name, words))
            .when_some(pending, |row, why| {
                row.child(
                    div()
                        .flex_none()
                        .text_color(rgb(match why {
                            Pending::Own => UPDATING,
                            Pending::Beneath => QUIET,
                        }))
                        .child("⟳"),
                )
            })
            .child(Self::eye(
                ("layer-shown", index),
                visible,
                &layer.name,
                cx,
                move |this| {
                    if let Some(layer) = this.document.layer_mut(id) {
                        layer.visible = !layer.visible;
                    }
                },
            ))
            .on_drag(DragLayer(id), move |_, _, _, cx| {
                cx.new(|_| DragLabel(label.clone()))
            })
            // A dragged layer that would go beside this one is marked by a
            // line in the gap it would go to; one that would go into this
            // row lights the row.
            .relative()
            .when(drop == Some(DropPlace::Into), |row| row.bg(rgb(SELECTED)))
            .when_some(
                drop.filter(|place| *place != DropPlace::Into),
                |row, place| row.child(Self::drop_line(place)),
            )
            // A step lights the row when dropping it there makes it this
            // layer's own: not its own step, which would stay where it is,
            // and not onto an adjustment layer, which takes no steps.
            .drag_over::<DragStep>(move |style, dragged, _, _| {
                if takes_steps && !own_steps.contains(&dragged.0) {
                    style.bg(rgb(SELECTED))
                } else {
                    style
                }
            })
            // Which half of the row the pointer is over, for the drop and
            // for its mark.
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DragLayer>, _, cx| {
                    let position = event.event.position;
                    let over = event
                        .bounds
                        .contains(&position)
                        .then(|| (id, position.y > event.bounds.center().y, event.drag(cx).0));
                    this.mark_drop(id, over, cx);
                }),
            )
            // A right click opens the row's menu.
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    this.select(Row::Layer(id));
                    this.layer_menu = Some((id, event.position));
                    this.refresh_canvas();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(move |this, dragged: &DragLayer, _, cx| {
                this.drop_layer_on(dragged.0, id);
                this.refresh_canvas();
                cx.notify();
            }))
            .on_drop(cx.listener(move |this, dragged: &DragStep, _, cx| {
                this.drop_step_on(dragged.0, id);
                this.refresh_canvas();
                cx.notify();
            }))
            .into_any_element()
    }

    /// For a star removal on a layer or the picture, a row under it for the
    /// stars it takes out, which go back right after it: what a person sees
    /// of the new image a tool makes, with a switch that leaves them out.
    fn stars_row(
        &self,
        step: &StepRecord,
        indent: f32,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if step.kind.name() != crate::studio_model::flow_operations::STAR_REMOVAL {
            return None;
        }
        let id = step.id;
        let shown = super::late_tools::stars_shown(step);
        let words = match (shown, self.late.has(id)) {
            (_, false) => "made when the tools run",
            (true, true) => "screened back after it",
            (false, true) => "left out",
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .ml(px(indent))
                .child(Self::child_mark())
                .child(Self::named("Stars it took out", words))
                .child(Self::eye(
                    ("stars-shown", index),
                    shown,
                    "the stars it took out",
                    cx,
                    move |this| {
                        let Some((_, step)) = this.document.step(id) else {
                            return;
                        };
                        let mut tool = crate::studio_model::tool_of(step)
                            .cloned()
                            .unwrap_or_default();
                        tool[crate::studio_model::STARS_SHOWN_KEY] = (!shown).into();
                        this.document.set_step_settings(id, tool);
                    },
                ))
                .into_any_element(),
        )
    }

    /// A row for an edit that belongs to one layer, indented under it.
    fn layer_step_row(
        &self,
        index: usize,
        layer: &LayerRecord,
        step: &StepRecord,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = step.id;
        let row = Row::LayerStep {
            layer: layer.id,
            step: id,
        };
        let label: SharedString = step.kind.name().to_string().into();
        let draggable = matches!(step.kind, StepKind::Operation { .. });
        let indent = (self.document.ancestors(layer.id).len() + 1) as f32 * CHILD_INDENT;
        self.step_row(
            StepRowAt {
                key: ("layer-step", index),
                row,
                indent,
                shared: false,
                controls: true,
            },
            step,
            self.step_words(StageKind::Combine, step, format!("{} only", layer.name)),
            cx,
        )
        .when(draggable, |row| {
            row.on_drag(DragStep(id), move |_, _, _, cx| {
                cx.new(|_| DragLabel(label.clone()))
            })
        })
        // Another of this layer's own steps dragged here goes in the gap
        // above or below this row, by the half of the row the pointer is
        // over; a line marks the gap.
        .relative()
        .when_some(self.layer_step_drop(id), |row, place| {
            row.child(Self::drop_line(place))
        })
        .on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<DragStep>, _, cx| {
                let position = event.event.position;
                let over = event
                    .bounds
                    .contains(&position)
                    .then(|| (id, position.y > event.bounds.center().y, event.drag(cx).0));
                this.mark_drop(id, over, cx);
            }),
        )
        .on_drop(cx.listener(move |this, dragged: &DragStep, _, cx| {
            // Below the row is before `id` in the order the steps run.
            let after = !this
                .drop_lower
                .take()
                .is_some_and(|(over, lower)| over == id && lower);
            this.drop_dragged = None;
            if this.document.move_layer_step_beside(dragged.0, id, after) {
                if let Some(layer) = this.document.layer_of_step(dragged.0) {
                    this.selected = Row::LayerStep {
                        layer,
                        step: dragged.0,
                    };
                }
                this.refresh_canvas();
            }
            cx.notify();
        }))
        .into_any_element()
    }

    /// Where the layer's own step being dragged would go if dropped on the
    /// row of `target`, another own step of the same layer, while the
    /// pointer is over that row: above it or below it. `None` when the drop
    /// would be refused or would change nothing.
    fn layer_step_drop(&self, target: Uuid) -> Option<DropPlace> {
        let (over, lower) = self.drop_lower?;
        let dragged = self.drop_dragged?;
        if over != target {
            return None;
        }
        // Above the row is after `target` in the order the steps run.
        self.document
            .layer_step_drop_index(dragged, target, !lower)
            .map(|_| {
                if lower {
                    DropPlace::Below
                } else {
                    DropPlace::Above
                }
            })
    }

    /// The gaps beneath the layer at `index`, where a dragged row can be
    /// dropped: inside each group the layer closes, innermost first, and
    /// outside them all at the bottom of the stack or of a top-level group.
    fn slots_beneath(&self, index: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let layers = self.document.layers();
        let layer = &layers[index];
        let mut slots = Vec::new();
        // The groups this row is in, or is, outermost first.
        let mut around = self.document.ancestors(layer.id);
        if layer.source == LayerSource::Group {
            around.push(layer.id);
        }
        // The groups the layer beneath is in too.
        let below: Vec<Uuid> = index
            .checked_sub(1)
            .map(|below| self.document.ancestors(layers[below].id))
            .unwrap_or_default();
        let mut outside = true;
        for group in around.iter().rev() {
            slots.push(self.drop_slot(index, Some(*group), cx));
            if below.contains(group) {
                outside = false;
                break;
            }
        }
        if outside {
            slots.push(self.drop_slot(index, None, cx));
        }
        slots
    }

    /// The layers as `rows` lists them: the top layer first, as layer lists
    /// are read, each followed by its own edits with the last to run on
    /// top. A group is above its members, so its members follow it,
    /// indented.
    fn layer_rows(&self, rows: &[TreeRow], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let layers = self.document.layers();
        let mut drawn = vec![self.drop_slot(layers.len(), None, cx)];
        // The layer whose rows are being drawn: the gaps beneath it follow
        // its last own edit.
        let mut open: Option<usize> = None;
        let updating = self.layers_updating();
        // The shadows of the steps of a group of inputs that are drawn on
        // the group of layers whose rows are being drawn. They run before
        // the group's own edits, so they follow them.
        let mut shadows: Vec<AnyElement> = Vec::new();
        for listed in rows
            .iter()
            .filter(|listed| listed.section == TreeSection::Layers)
        {
            match &listed.row {
                Row::Layer(id) => {
                    drawn.append(&mut shadows);
                    if let Some(above) = open.take() {
                        drawn.extend(self.slots_beneath(above, cx));
                    }
                    let Some(index) = layers.iter().position(|layer| layer.id == *id) else {
                        continue;
                    };
                    drawn.push(self.layer_row(index, &layers[index], &updating, cx));
                    shadows = self.combined_step_shadows(index, &layers[index], cx);
                    open = Some(index);
                }
                Row::LayerStep { layer, step } => {
                    let found = layers
                        .iter()
                        .enumerate()
                        .find(|(_, own)| own.id == *layer)
                        .and_then(|(index, own)| {
                            let at = own.steps.iter().position(|own| own.id == *step)?;
                            Some((index, own, at))
                        });
                    let Some((index, layer, at)) = found else {
                        continue;
                    };
                    let step = &layer.steps[at];
                    drawn.push(self.layer_step_row(index * 64 + at, layer, step, cx));
                    let indent =
                        (self.document.ancestors(layer.id).len() + 2) as f32 * CHILD_INDENT;
                    drawn.extend(self.stars_row(step, indent, 1000 + index * 64 + at, cx));
                }
                _ => {}
            }
        }
        drawn.append(&mut shadows);
        if let Some(above) = open {
            drawn.extend(self.slots_beneath(above, cx));
        }
        drawn
    }

    /// The layers that do not show the document yet: those with work of
    /// their own still to do, and those drawn from one of them.
    ///
    /// A layer's own work is a tool on it that has not run on what it reads
    /// now, an input it shows whose steps the picture has not been prepared
    /// with, or a plane worked out from the whole image that is not done,
    /// such as its stars stretched. The layers that read it follow up the
    /// stack: the groups it is in, and each adjustment or tool layer above
    /// it that changes what is beneath.
    fn layers_updating(&self) -> Updating {
        use psf_studio_scene::late_tools::LateOn;
        let layers = self.document.layers();
        let mut own: std::collections::HashSet<Uuid> = std::collections::HashSet::new();
        for late in self.late_to_run() {
            match late.on {
                LateOn::Layer(layer) | LateOn::Beneath(layer) => {
                    own.insert(layer);
                }
            }
        }
        // The inputs to prepare again, and the bands of the planes not
        // worked out yet.
        let mut bands: Vec<String> = self.inputs_to_run();
        for key in self.scene_planes().missing.iter().cloned() {
            if self.derive_failed(&key) {
                continue;
            }
            // A plane of stars is read by the layers that show those
            // stars; the inputs it is worked out with are listed first.
            let names = key
                .bands
                .iter()
                .filter_map(|band| self.band_info.names.get(*band));
            let (stars, others): (Vec<&String>, Vec<&String>) =
                names.partition(|name| name.is_stars());
            let read = if stars.is_empty() { others } else { stars };
            bands.extend(read.into_iter().cloned());
        }
        for layer in layers {
            if let LayerSource::Band { band } = &layer.source
                && bands
                    .iter()
                    .any(|other| other == band || other == band.stack())
            {
                own.insert(layer.id);
            }
        }
        let mut beneath = std::collections::HashSet::new();
        for (at, layer) in layers.iter().enumerate() {
            if !own.contains(&layer.id) {
                continue;
            }
            let around = self.document.ancestors(layer.id);
            beneath.extend(around.iter().copied());
            for above in &layers[at + 1..] {
                let reads_it = above.source.is_adjustment()
                    && above.group.is_none_or(|group| around.contains(&group));
                if reads_it {
                    beneath.insert(above.id);
                }
            }
        }
        Updating { own, beneath }
    }

    /// A shadow row for each adjustment of a group of inputs that is drawn
    /// on the group of layers `layer`, on what its members make together
    /// ([`crate::studio_model::Document::combined_steps_on`]). The step
    /// itself is a step of the inputs, listed under each of them; the
    /// shadow shows where it takes effect. A click selects the step under
    /// its first input, where its settings are.
    fn combined_step_shadows(
        &self,
        index: usize,
        layer: &LayerRecord,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if layer.source != LayerSource::Group {
            return Vec::new();
        }
        let indent = (self.document.ancestors(layer.id).len() + 1) as f32 * CHILD_INDENT;
        self.document
            .combined_steps_on(layer.id)
            .into_iter()
            .rev()
            .enumerate()
            .map(|(at, (step, channel))| {
                let row = Row::InputStep {
                    channel,
                    step: step.id,
                };
                // "R stars, G stars, B stars", from "All of R stars, ...".
                let inputs = step.band.as_deref().map_or(String::new(), |band| {
                    let label = self.document.target_label(
                        &crate::studio_model::StepTarget::InputGroup(band.to_string()),
                        false,
                    );
                    label.trim_start_matches("All of ").to_string()
                });
                self.step_row(
                    StepRowAt {
                        key: ("combined-shadow", index * 64 + at),
                        row,
                        indent,
                        shared: true,
                        controls: false,
                    },
                    step,
                    format!("applied here · step of {inputs}"),
                    cx,
                )
                .into_any_element()
            })
            .collect()
    }

    /// The document's masks, each a row of its own, between the layers
    /// they limit and the inputs they are made from. First the masks layers
    /// share: such a mask is changed in one place, for every layer behind
    /// it. Then every layer or group a mask limits, by its own mask or by
    /// the mask of the layer it is clipped to: selecting the row shows
    /// that mask in gray.
    fn mask_rows(&self, listed: &[TreeRow], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let listed: Vec<&Row> = listed
            .iter()
            .filter(|listed| listed.section == TreeSection::Masks)
            .map(|listed| &listed.row)
            .collect();
        let masks = self.document.masks();
        let limited = crate::studio_model::layer_masks(&self.document);
        // The heading has New mask beside it, so a mask can be made before
        // any layer has one. A new mask reads the picture's first input;
        // its pixel math, in the inspector, changes that.
        let first_input = self.document.inputs().into_iter().next();
        let mut rows = vec![div()
            .flex()
            .items_center()
            .justify_between()
            .child(Self::heading("Masks"))
            .children(first_input.map(|input| {
                Self::act("New mask", "mask-new", false, cx, move |this| {
                    let mask = this
                        .document
                        .add_mask(crate::studio_model::SharedMask::new(vec![input.clone()]));
                    this.selected = Row::Mask(mask);
                })
                .tooltip(super::top_bar::tip(
                    "New mask",
                    "A mask computed from the inputs",
                ))
            }))
            .into_any_element()];
        rows.push(
            div()
                .flex()
                .justify_end()
                .gap_1()
                .child(
                    Self::button(
                        if self.looking_for_objects() {
                            "Finding objects…"
                        } else {
                            "From catalog"
                        },
                        "mask-from-catalog",
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_menu = None;
                        this.find_objects(super::sky_objects::Wanted::Mask, cx);
                        this.refresh_canvas();
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .tooltip(super::top_bar::tip(
                        "From catalog",
                        "A mask of a galaxy, nebula or cluster",
                    )),
                )
                .child(
                    Self::button(
                        if self.finding_depth() {
                            "Stop finding"
                        } else {
                            "From depth"
                        },
                        "mask-from-depth",
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_menu = None;
                        if this.finding_depth() {
                            this.stop_depth_search();
                        } else {
                            this.find_depth(super::depth::Wanted::Mask, false);
                        }
                        this.refresh_canvas();
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .tooltip(if self.finding_depth() {
                        super::top_bar::tip("Stop finding", "Stop looking for depth planes")
                    } else {
                        super::top_bar::tip(
                            "From depth",
                            "A mask of a cloud nearer or farther than the nebula",
                        )
                    }),
                )
                .into_any_element(),
        );
        // A layer's mask row, at `indent`, with `words` after its name.
        let layer_row = |index: usize,
                         mask: &crate::studio_model::LayerMask,
                         indent: f32,
                         words: String,
                         cx: &mut Context<Self>| {
            // A clipped layer is marked as the stack marks a row that
            // belongs to the row beneath it.
            let mark = if mask.clip.is_some() { "↳" } else { "◐" };
            self.tree_row(
                ("layer-mask", index),
                Row::LayerMask(mask.layer),
                indent,
                cx,
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                self.opens_step_menu(Row::LayerMask(mask.layer), cx),
            )
            .child(div().w(px(14.0)).text_color(rgb(QUIET)).child(mark))
            .child(Self::named(mask.title(), words))
            .into_any_element()
        };
        // The computed mask each layer is behind, and whether the layer
        // uses its inverse.
        let uses = |layer: Uuid| {
            self.document
                .layers()
                .iter()
                .find(|other| other.id == layer)
                .and_then(|other| match &other.mask {
                    Some(crate::studio_model::MaskRecord::Shared { mask, inverted }) => {
                        Some((*mask, *inverted))
                    }
                    _ => None,
                })
        };
        let mut nested: Vec<usize> = Vec::new();
        for (index, mask) in masks.iter().enumerate() {
            if !listed.contains(&&Row::Mask(mask.id)) {
                continue;
            }
            let mut words = vec![format!(
                "shared by {}",
                counted(self.document.layers_using_mask(mask.id).count(), "layer")
            )];
            if !mask.touch_ups.is_empty() {
                words.push(counted(mask.touch_ups.len(), "touch-up"));
            }
            rows.push(
                self.tree_row(("mask", index), Row::Mask(mask.id), 0.0, cx)
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        self.opens_step_menu(Row::Mask(mask.id), cx),
                    )
                    .child(div().w(px(14.0)).text_color(rgb(QUIET)).child("◑"))
                    .child(Self::named(mask.name.clone(), words.join(" · ")))
                    .into_any_element(),
            );
            // The layers behind this mask, under it: each is this mask or
            // its inverse, not a mask of its own.
            for (at, layer_mask) in limited.iter().enumerate() {
                let Some((used, inverted)) = uses(layer_mask.layer) else {
                    continue;
                };
                if used != mask.id || !listed.contains(&&Row::LayerMask(layer_mask.layer)) {
                    continue;
                }
                nested.push(at);
                let words = if inverted {
                    "uses the inverse (weak)"
                } else {
                    "uses the mask (strong)"
                };
                rows.push(layer_row(at, layer_mask, 14.0, words.to_string(), cx));
            }
        }
        for (index, mask) in limited.iter().enumerate() {
            if nested.contains(&index) || !listed.contains(&&Row::LayerMask(mask.layer)) {
                continue;
            }
            rows.push(layer_row(index, mask, 0.0, mask.made_of().join(" · "), cx));
        }
        rows
    }

    // ---- the pane -------------------------------------------------------

    /// The head of the Stars and lines part, which folds. The part starts
    /// open, and a person's choice lasts while the window does.
    fn stars_head(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div()
            .id("stars-head")
            .flex()
            .gap_1()
            .pt_2()
            .text_xs()
            .text_color(rgb(QUIET))
            .cursor_pointer()
            // The part stays open while a row of it is selected, so the
            // arrow follows what is listed.
            .child(if self.folds.stars_are_folded(&self.selected) {
                "▸"
            } else {
                "▾"
            })
            .child("Stars and lines")
            .on_click(cx.listener(|this, _, _, cx| {
                this.folds.stars_folded = !this.folds.stars_folded;
                cx.stop_propagation();
                cx.notify();
            }))
    }

    /// What can be added to the selected input of a section, beside the
    /// section's heading: an adjustment after its stretch, and, for an
    /// input of stacks, a tool or a step before it. The stars and lines a
    /// tool took out take adjustments and a stretch only: their samples are
    /// made by the tool. With no input of the section selected, a note says
    /// to select one.
    fn input_add_row(&self, section: TreeSection, cx: &mut Context<Self>) -> gpui::Div {
        let row = self.input_step_add_row(section, cx);
        if section != TreeSection::Inputs {
            return row;
        }
        // A new input, beside what is added to the selected one.
        div().flex().flex_col().gap_1().child(row).child(
            div().flex().flex_wrap().gap_1().child(
                Self::button("Add input from a file…", "inputs-add-file", false)
                    .tooltip(super::top_bar::tip(
                        "Add input from a file",
                        "A stack, stars or comet file",
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pick_picture_files(cx);
                        cx.stop_propagation();
                    })),
            ),
        )
    }

    fn input_step_add_row(&self, section: TreeSection, cx: &mut Context<Self>) -> gpui::Div {
        let stars = section == TreeSection::Stars;
        // A group's row adds to the group's first input, which offers the
        // group's choices too.
        let channel = self
            .selected
            .input()
            .or(match &self.selected {
                Row::InputGroup { first, .. } => Some(first.as_str()),
                _ => None,
            })
            .filter(|channel| !channel.is_stack() == stars)
            .map(str::to_string);
        let key = if stars { "stars" } else { "inputs" };
        let Some(channel) = channel else {
            return div().children(Self::help(if stars {
                "Select stars or lines to add a step to them."
            } else {
                "Select an input to add a step to it."
            }));
        };
        let label = self.document.input_label(&channel);
        // In the groups the layers' menu lists them in.
        let mut adjustments: Vec<super::widgets::Pick> = Vec::new();
        let mut index = 0usize;
        for (group, (heading, names)) in crate::studio_model::PICTURE_STEP_GROUPS.iter().enumerate()
        {
            adjustments.push(Self::pick_heading(
                *heading,
                (
                    SharedString::from(format!("{key}-add-adjustment-group")),
                    group,
                ),
            ));
            for name in names.iter().copied() {
                let channel = channel.clone();
                adjustments.push(Self::pick(
                    name,
                    (SharedString::from(format!("{key}-add-adjustment")), index),
                    false,
                    cx,
                    move |this| {
                        this.add_input_adjustment(&channel, name);
                    },
                ));
                index += 1;
            }
        }
        // An input of a color group, or the stars of one, can take one for
        // the whole group, which each of its inputs lists.
        if let Some((group, members)) = crate::studio_model::input_group_of(&channel) {
            let channels = self.document.channels();
            let together = members
                .iter()
                .filter(|member| channels.contains(member))
                .map(|member| self.document.input_label(member))
                .collect::<Vec<_>>()
                .join(", ");
            adjustments.push(Self::pick_heading(
                format!("On all of {together}"),
                (
                    SharedString::from(format!("{key}-add-group-heading")),
                    0usize,
                ),
            ));
            for (index, name) in input_adjustments().iter().enumerate() {
                let (name, channel, group) = (*name, channel.clone(), group.clone());
                adjustments.push(Self::pick(
                    format!("{name} on all of {together}"),
                    (
                        SharedString::from(format!("{key}-add-group-adjustment")),
                        index,
                    ),
                    false,
                    cx,
                    move |this| this.add_group_adjustment(&group, &channel, name),
                ));
            }
        }
        let tools = {
            let channel = channel.clone();
            Self::tool_picks(
                if stars {
                    "stars-add-tool"
                } else {
                    "inputs-add-tool"
                },
                cx,
                move |this, step| this.add_input_tool(&channel, step),
            )
        };
        // A line with its continuum subtracted, and a sum of lines, are
        // made after the tools run, from their inputs' last states: tools
        // go on those inputs. A part a star removal kept apart from the
        // stars, such as their halos, is made by that removal, and no tool
        // runs on it.
        let takes_tools = !channel.is_line() && !channel.is_sum() && !channel.is_star_part();
        let mut steps = vec![{
            let channel = channel.clone();
            Self::pick(
                "Stretch",
                (SharedString::from(format!("{key}-add-step")), 0),
                false,
                cx,
                move |this| {
                    this.add_input_stretch(&channel);
                },
            )
        }];
        if takes_tools {
            let channel = channel.clone();
            steps.push(Self::pick(
                "Deconvolution",
                (SharedString::from(format!("{key}-add-step")), 1),
                false,
                cx,
                move |this| this.add_deconvolution(&channel),
            ));
        }
        // A group of stacks takes a Linear fit, once.
        let channels = self.document.channels();
        let fits =
            crate::studio_model::nesting_group(&self.document, &channel).filter(|(group, _)| {
                crate::studio_model::fit_reference(group, &serde_json::Value::Null, &channels)
                    .is_some()
                    && !self
                        .document
                        .stage(StageKind::Linear)
                        .steps
                        .iter()
                        .any(|step| {
                            step.kind.name() == crate::studio_model::flow_operations::LINEAR_FIT
                                && step.band.as_deref() == Some(group.as_str())
                        })
            });
        if let Some((group, members)) = fits {
            let together = members
                .iter()
                .map(|member| self.document.input_label(member))
                .collect::<Vec<_>>()
                .join(", ");
            let channel = channel.clone();
            steps.push(Self::pick(
                format!("Linear fit of {together}"),
                (SharedString::from(format!("{key}-add-step")), 2),
                false,
                cx,
                move |this| {
                    this.add_step_to(
                        crate::studio_model::StepTarget::InputGroup(group.clone()),
                        super::panes::operation(
                            crate::studio_model::flow_operations::LINEAR_FIT,
                            crate::image_steps::Accepts::Linear,
                        ),
                        crate::studio_model::InHand::input(&channel),
                    )
                },
            ));
        }
        // An input takes a Weighted sum, once for its set of stacks: a
        // narrowband line the picture's synthetic luminance, and
        // luminance, red, green or blue the super luminance, or the sum
        // of the colors when the set has no luminance stack.
        let number = channel.role_and_number().1;
        let offered = [
            Some(crate::studio_model::line_sum_input(number)),
            crate::studio_model::broadband_sum_input(&channels, number),
        ];
        for (at, sum) in offered.into_iter().flatten().enumerate() {
            // A picture whose Weighted sum step a person removed is
            // offered it again: the input and its stretch stay, and the
            // step is added.
            let has_sum = self
                .document
                .stage(StageKind::Linear)
                .steps
                .iter()
                .any(|step| {
                    step.kind.name() == crate::studio_model::flow_operations::LINE_SUM
                        && step.band.as_deref() == Some(sum.as_str())
                });
            let sums = takes_tools
                && !channel.is_stars()
                && !has_sum
                && crate::studio_model::sum_inputs(&sum, &channels)
                    .is_some_and(|inputs| inputs.contains(&channel));
            if sums {
                steps.push(Self::pick(
                    self.document.input_label(&sum),
                    (SharedString::from(format!("{key}-add-step")), 3 + at),
                    false,
                    cx,
                    move |this| {
                        if let Some(sum) = this.document.add_sum(&sum) {
                            this.selected = Row::Input(sum);
                        }
                    },
                ));
            }
        }
        let adjustment_menu = format!("{key}-add-adjustment");
        let tool_menu = format!("{key}-add-tool");
        let step_menu = format!("{key}-add-step");
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(Self::note(format!("Add to {label}")))
                    .child(self.menu_head(
                        &adjustment_menu,
                        "Adjustment",
                        "Add adjustment",
                        "After the input's stretch",
                        false,
                        cx,
                    ))
                    .when(takes_tools, |row| {
                        row.child(self.menu_head(
                            &tool_menu,
                            "Tool",
                            "Add tool",
                            "Run a tool on the input",
                            false,
                            cx,
                        ))
                    })
                    .child(self.menu_head(
                        &step_menu,
                        "Step",
                        "Add step",
                        if takes_tools {
                            "A Stretch or a Deconvolution"
                        } else {
                            "A Stretch of its own"
                        },
                        false,
                        cx,
                    )),
            )
            .children(self.menu_picks(&adjustment_menu, adjustments))
            .children(
                takes_tools
                    .then(|| self.menu_picks(&tool_menu, tools))
                    .flatten(),
            )
            .children(self.menu_picks(&step_menu, steps))
    }

    /// Gives the open picture what a stack file of `channels` needs before
    /// the picture is prepared with it. A stack is a new input with a
    /// stretch. Stars need the input they are the stars of, and a stack
    /// made on a comet the input of its channel made on the stars; the run
    /// that prepares the picture gives each an input. Returns why the file
    /// cannot be added, when it cannot.
    pub(super) fn take_file_channels(
        &mut self,
        channels: &[String],
        holds: super::open::Holds,
    ) -> Result<(), String> {
        let known = self.document.channels();
        if holds == super::open::Holds::Stars {
            for channel in channels {
                let label = self.document.input_label(channel);
                if !known.contains(channel) {
                    return Err(format!("Not added: these are the stars of {label}, and the picture has no {label} input. Add the {label} stack first."));
                }
                if known.contains(&crate::studio_model::stars_channel(channel)) {
                    return Err(format!(
                        "Not added: the picture already has stars of {label}"
                    ));
                }
            }
        } else if holds == super::open::Holds::Comet {
            // The stacks made on the comet are the second set, which the
            // run gives inputs; each is placed by its channel's first.
            for channel in channels {
                let label = self.document.input_label(channel);
                if !known.contains(channel) {
                    return Err(format!("Not added: this is the stack of {label} made on the comet, and is placed by the {label} stack made on the stars from the same frames. Add that stack first."));
                }
                let second = crate::studio_model::numbered(channel, 2);
                if known.contains(&second) {
                    return Err(format!(
                        "Not added: the picture already has a second {label} stack, {}",
                        self.document.input_label(&second)
                    ));
                }
            }
        } else {
            let Some(channel) = channels.first() else {
                return Ok(());
            };
            if known.contains(channel) {
                return Err(format!(
                    "Not added: the picture already has a {} input",
                    self.document.input_label(channel)
                ));
            }
            let source = StepRecord::new(StepKind::Operation {
                operation: crate::studio_model::flow_operations::CHANNEL_STACK.to_string(),
                accepts: crate::image_steps::Accepts::Linear,
                settings: serde_json::json!({}),
            })
            .for_band(channel);
            if let Err(why) = self
                .document
                .insert_step(StageKind::Sources, usize::MAX, source)
            {
                return Err(format!("Not added: {why}"));
            }
            self.add_input_stretch(channel);
            self.selected = Row::Input(channel.clone());
        }
        Ok(())
    }

    /// Adds stack files to the open picture. One file that needs no choice
    /// is added at once ([`Self::add_input_file`]): a stack of a channel
    /// the picture does not have, a file named for its stars, or a stack
    /// whose headers record its comet. Any other file goes on Setup's list
    /// of stack files, where a person chooses its channel and what it
    /// holds, and Setup opens.
    pub(super) fn add_input_files(&mut self, files: Vec<std::path::PathBuf>) {
        use psf_studio_core::prepare::{channel_of_file, picture_files};
        let Some(store) = self.store_path().map(std::path::Path::to_path_buf) else {
            self.say("Not added: no picture is open");
            return;
        };
        let folder = psf_studio_core::tools::host::sources_folder(&store);
        if picture_files(&folder).is_none() {
            self.say("Not added: this picture's stacks come from a PSF Guard server. Add the stack to the target's build in PSF Guard, then open the target again.");
            return;
        }
        if let [file] = files.as_slice() {
            let kind = match super::open::Holds::shown_by(file) {
                Some(super::open::Holds::Stars) => Some(AddedFile::Stars),
                Some(super::open::Holds::Comet) => Some(AddedFile::Comet),
                _ => {
                    let known = self.document.channels();
                    channel_of_file(file)
                        .ok()
                        .and_then(|role| psf_studio_core::color::role_name(role).ok())
                        .is_some_and(|channel| !known.contains(&channel))
                        .then_some(AddedFile::Stack)
                }
            };
            if let Some(kind) = kind {
                self.add_input_file(file.clone(), kind);
                return;
            }
        }
        let count = files.len();
        self.add_picture_files(files);
        self.open_setup();
        self.say(if count == 1 {
            "Added to Stack files in Picture setup. Choose what the file holds there, then click Prepare the picture again."
        } else {
            "Added to Stack files in Picture setup. Choose what each file holds there, then click Prepare the picture again."
        });
    }

    /// Adds the stack `file` to the open picture as a new input: its
    /// channel is read from its FILTER header or its name, the document
    /// gets the input with a stretch, and the picture is prepared again
    /// with the file among its stacks. The picture keeps its layers and
    /// steps; the new input is shown once a layer is given it.
    ///
    /// With `stars`, or for a file named for its stars
    /// ([`is_stars_file_name`]), the file holds the stars of the picture's
    /// stack of its channel: StarXTerminator's or StarNet's stars, of that
    /// stack's size. They become that input's stars, as a star removal's
    /// would, and the run that prepares the picture gives them an input and
    /// a layer. A one-shot-color picture takes stars of three channels,
    /// split as its stack is.
    ///
    /// As [`AddedFile::Comet`], or for a file whose headers record its
    /// comet ([`is_comet_stack_file`]), the file is the stack of one of
    /// the picture's inputs made on a comet. It joins the picture's second
    /// set, which is placed by the stacks made on the stars, and the
    /// picture becomes a comet's ([`Document::follow_comet`]). A
    /// one-shot-color comet stack gives three channels, split as the
    /// picture's stack is.
    ///
    /// Returns whether the run that prepares the picture started.
    ///
    /// [`is_comet_stack_file`]: psf_studio_core::prepare::is_comet_stack_file
    /// [`Document::follow_comet`]: crate::studio_model::Document::follow_comet
    pub(super) fn add_input_file(&mut self, file: std::path::PathBuf, kind: AddedFile) -> bool {
        use psf_studio_core::prepare::{
            channel_of_file, is_comet_stack_file, is_stars_file_name, osc_origins, picture_files,
            picture_marks,
        };
        let Some(store) = self.store_path().map(std::path::Path::to_path_buf) else {
            self.say("Not added: no picture is open");
            return false;
        };
        let folder = psf_studio_core::tools::host::sources_folder(&store);
        let Some(mut files) = picture_files(&folder) else {
            self.say("Not added: this picture's stacks come from a PSF Guard server. Add the stack to the target's build in PSF Guard, then open the target again.");
            return false;
        };
        if self.is_running() {
            self.say("Not added: wait for the run under way to end, then add the input");
            return false;
        }
        let stars = kind == AddedFile::Stars || is_stars_file_name(&file);
        let comet = !stars && (kind == AddedFile::Comet || is_comet_stack_file(&file));
        // The picture's one-shot-color stacks keep their modes, and stars
        // of three channels are split as the picture's first one is.
        let origins = osc_origins(&folder);
        let mut modes: std::collections::BTreeMap<_, _> = origins
            .iter()
            .map(|origin| (origin.file.clone(), origin.split.mode))
            .collect();
        // A stack of three planes is one-shot color.
        let roles = if psf_studio_core::osc::planes(&file).is_ok_and(|planes| planes == 3) {
            if !stars && !comet {
                self.say("Not added: a one-shot-color stack is several channels. Open it as a picture of its own.");
                return false;
            }
            if let Some(first) = origins.first() {
                modes.insert(file.clone(), first.split.mode);
            }
            match super::open::split_of_file(&file, &modes) {
                Some(split) => split.mode.roles().to_vec(),
                None => {
                    self.say("Not added: the file could not be read");
                    return false;
                }
            }
        } else {
            match channel_of_file(&file) {
                Ok(role) => vec![role],
                Err(why) => {
                    self.say(&format!(
                        "Not added: {why:#}. Rename the file to end in its filter, such as M42_Ha.fits, or set its FILTER header."
                    ));
                    return false;
                }
            }
        };
        let Ok(channels) = roles
            .iter()
            .map(|role| psf_studio_core::color::role_name(*role))
            .collect::<Result<Vec<_>, _>>()
        else {
            self.say("Not added: the file's filter is not one a picture takes");
            return false;
        };
        let holds = if stars {
            super::open::Holds::Stars
        } else if comet {
            super::open::Holds::Comet
        } else {
            super::open::Holds::Stack
        };
        if let Err(why) = self.take_file_channels(&channels, holds) {
            self.say(&why);
            return false;
        }
        // The run reads the document from its file.
        if let Err(why) = self.save_document_now() {
            self.say(&format!("Not added: the picture was not saved: {why}"));
            return false;
        }
        let mut marked = picture_marks(&folder);
        if stars {
            marked.stars.push(file.clone());
        }
        if comet {
            marked.comets.push(file.clone());
        }
        files.push(file);
        let splits = files
            .iter()
            .map(|file| super::open::split_of_file(file, &modes))
            .collect();
        let name = store
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        // A file opened as a channel a person chose stays that channel.
        let roles = psf_studio_core::prepare::picture_roles(&folder);
        self.prepare_files_here(&name, files, splits, marked, roles, None)
    }

    /// Gives the input `channel` the adjustment `name` after its last
    /// Stretch-stage step, and selects it.
    fn add_input_adjustment(&mut self, channel: &str, name: &str) {
        let step = super::panes::operation(name, crate::image_steps::Accepts::Display);
        self.add_step_to(
            crate::studio_model::StepTarget::Input(channel.to_string()),
            step,
            crate::studio_model::InHand::input(channel),
        );
    }

    /// Gives the color group `group` the adjustment `name` after the
    /// Stretch-stage steps of `channel`, one of its inputs, and selects it
    /// under that input. Each input of the group lists it.
    fn add_group_adjustment(&mut self, group: &str, channel: &str, name: &str) {
        let step = super::panes::operation(name, crate::image_steps::Accepts::Display);
        self.add_step_to(
            crate::studio_model::StepTarget::InputGroup(group.to_string()),
            step,
            crate::studio_model::InHand::input(channel),
        );
    }

    /// Gives the input `channel` a Stretch step after its others, and
    /// selects it.
    fn add_input_stretch(&mut self, channel: &str) {
        let step = super::panes::stretch_step(&self.document, Some(channel));
        self.add_step_to(
            crate::studio_model::StepTarget::Input(channel.to_string()),
            step,
            crate::studio_model::InHand::input(channel),
        );
    }

    /// Gives the input `channel` the tool `step`, where a new tool of its
    /// kind goes among the input's Linear steps, and selects it.
    fn add_input_tool(&mut self, channel: &str, step: StepRecord) {
        self.add_step_to(
            crate::studio_model::StepTarget::Input(channel.to_string()),
            step,
            crate::studio_model::InHand::input(channel),
        );
    }

    /// The rows of the final picture, as `rows` lists them.
    fn picture_rows(&self, rows: &[TreeRow], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut drawn = Vec::new();
        for listed in rows
            .iter()
            .filter(|listed| listed.section == TreeSection::Picture)
        {
            if listed.row == Row::Final {
                drawn.push(
                    self.tree_row("final", Row::Final, 0.0, cx)
                        .child(Self::named(
                            Row::Final.name(&self.document).unwrap_or_default(),
                            Row::Final.words(&self.document),
                        ))
                        .into_any_element(),
                );
            }
        }
        drawn
    }

    pub(super) fn tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palettes_for(&self.document.channels())
            .into_iter()
            .find(|palette| self.document.uses_palette(palette))
            .map_or("layers, top first".to_string(), |palette| {
                format!("{} · layers, top first", palette.name)
            });
        // Every row in the order it is on screen, top first.
        let rows = tree_rows(&self.document, &self.selected, &self.folds);
        let flow = div()
            .id("tree")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.tree_scroll)
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .child(Self::heading("Picture"))
            .children(self.picture_rows(&rows, cx))
            .child(self.parts_bar(format!("Combine · {palette}"), cx))
            .children(self.layer_rows(&rows, cx))
            .children(self.mask_rows(&rows, cx))
            .child(div().mt_2().h(px(1.0)).bg(rgb(CONTROL)))
            // The stars and lines are taken out of the inputs, so they are
            // listed above them.
            .when(
                self.document.channels().iter().any(|c| !c.is_stack()),
                |tree| {
                    tree.child(self.stars_head(cx))
                        .child(self.input_add_row(TreeSection::Stars, cx))
                        .children(self.input_rows(&rows, TreeSection::Stars, cx))
                },
            )
            .child(Self::heading("Inputs"))
            .child(self.input_add_row(TreeSection::Inputs, cx))
            .children(self.input_rows(&rows, TreeSection::Inputs, cx))
            // The snapshots first: there are few, and the history under
            // them is as long as the session.
            .child(
                self.section("snapshots", "Snapshots", true, cx, |this, cx| {
                    this.snapshot_rows(cx)
                }),
            )
            .child(self.section("history", "History", true, cx, |this, cx| {
                this.history_rows(cx)
            }));
        // Setup draws nothing, so it is not a row of the order above: it
        // stays at the foot of the pane while the rows scroll.
        div()
            .flex_none()
            .w(px(self.tree_width))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(PANE))
            .child(flow)
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(rgb(CONTROL))
                    .child(self.setup_row(cx)),
            )
    }

    /// The document's edits, oldest first, as the History panel lists them:
    /// the document as opened, each edit done, and the edits undone, which
    /// are dimmed. Clicking one goes to the document after it.
    fn history_rows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (done, undone) = self.history.rows();
        let current = done.len();
        let rows = std::iter::once(("Opened", Maker::Person))
            .chain(done)
            .chain(undone)
            .map(|(words, by)| (words.to_string(), by))
            .enumerate()
            .map(|(position, (words, by))| {
                div()
                    .id(("history", position))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .text_xs()
                    .cursor_pointer()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .when(position == current, |row| row.bg(rgb(SELECTED)))
                    .text_color(rgb(if position > current { QUIET } else { TEXT }))
                    .when(by == Maker::Mcp, |row| {
                        row.aria_label(format!("{words}, made through the MCP server"))
                    })
                    .child(div().min_w_0().child(words))
                    .when(by == Maker::Mcp, |row| {
                        row.child(div().flex_none().text_color(rgb(QUIET)).child("MCP"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go_to_history(position);
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_0p5()
            .children(rows)
            .when(self.mcp_feed.hidden_with_edits(), |history| {
                history.child(
                    div()
                        .id("mcp-feed-show")
                        .px_2()
                        .py_0p5()
                        .text_xs()
                        .text_color(rgb(QUIET))
                        .cursor_pointer()
                        .role(gpui::Role::Button)
                        .child("Show MCP edits")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mcp_feed.show(true);
                            cx.notify();
                        })),
                )
            })
            .children(Self::help(
                "Click an edit to see the picture after it. The edits after it stay, dimmed, until you make a new one. MCP marks an edit a program made through PSF Studio's MCP server.",
            ))
    }
}

/// `base` moved `share` of the way toward `toward`, channel by channel.
fn mix_color(base: u32, toward: u32, share: f32) -> u32 {
    let channel = |color: u32, shift: u32| ((color >> shift) & 0xff) as f32;
    [16, 8, 0].iter().fold(0, |mixed, shift| {
        let from = channel(base, *shift);
        let value = from + (channel(toward, *shift) - from) * share;
        mixed | ((value.round().clamp(0.0, 255.0) as u32) << shift)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_model::{stack_label, stack_words};
    use crate::studio_model::{Document, TreeFolds};

    fn document(inputs: &[&str]) -> Document {
        let names: Vec<String> = inputs.iter().map(|input| input.to_string()).collect();
        super::super::panes::flow_document(&names)
    }

    fn operation(name: &str) -> StepRecord {
        StepRecord::new(StepKind::Operation {
            operation: name.to_string(),
            accepts: crate::image_steps::Accepts::Display,
            settings: serde_json::json!({}),
        })
    }

    /// The rows the tree draws, top of the screen first.
    fn on_screen(document: &Document, selected: &Row, folds: &TreeFolds) -> Vec<Row> {
        tree_rows(document, selected, folds)
            .into_iter()
            .map(|listed| listed.row)
            .collect()
    }

    #[test]
    fn a_new_picture_lists_the_final_picture_first_and_the_inputs_last() {
        let document = document(&["ha", "oiii", "sii", "ha@stars"]);
        // The tree as a window first shows it: nothing opened or folded.
        let rows = on_screen(&document, &Row::Final, &TreeFolds::default());
        let mut expected = vec![Row::Final];
        // The layer drawn last is listed first.
        expected.extend(
            document
                .layers()
                .iter()
                .rev()
                .map(|layer| Row::Layer(layer.id)),
        );
        expected.extend(
            crate::studio_model::layer_masks(&document)
                .iter()
                .map(|mask| Row::LayerMask(mask.layer)),
        );
        // The stars' part starts open, above the inputs it is taken from.
        expected.push(Row::Input("ha@stars".to_string()));
        // Ha, OIII and SII are nested under the lines' group, in its order.
        expected.push(Row::InputGroup {
            band: "lines".to_string(),
            first: "sii".to_string(),
        });
        expected.extend(["sii", "ha", "oiii"].map(|input| Row::Input(input.to_string())));
        assert_eq!(rows, expected);
        // Setup is not one of the rows: it is fixed at the foot of the pane.
        assert_eq!(stack_words(&document, "ha"), "as stacked, before any step");
    }

    #[test]
    fn a_selected_input_is_open_down_to_its_stack() {
        let document = document(&["ha", "oiii", "sii"]);
        let selected = Row::Input("oiii".to_string());
        let rows = on_screen(&document, &selected, &TreeFolds::default());
        let head = rows.iter().position(|row| *row == selected).unwrap();
        let steps = input_steps(&document, "oiii");
        assert!(!steps.is_empty());
        // Right under the input's row is its last step, and its first step
        // is right above its stack.
        assert_eq!(
            rows[head + 1],
            Row::InputStep {
                channel: "oiii".to_string(),
                step: steps.last().unwrap().id
            }
        );
        assert_eq!(
            rows[head + steps.len()],
            Row::InputStep {
                channel: "oiii".to_string(),
                step: steps[0].id
            }
        );
        assert_eq!(
            rows[head + steps.len() + 1],
            Row::InputStack("oiii".to_string())
        );
    }

    #[test]
    fn a_new_step_is_listed_at_the_top_of_its_group() {
        let mut document = document(&["ha", "oiii", "sii"]);
        let folds = TreeFolds::default();

        // A layer's own edit, added after the one it has.
        let layer = document.layers()[0].id;
        let first = operation("Curves");
        let second = operation("Tone and color");
        let (first_id, second_id) = (first.id, second.id);
        document.insert_layer_step(layer, first).unwrap();
        document.insert_layer_step(layer, second).unwrap();
        let rows = on_screen(&document, &Row::Final, &folds);
        let at = rows
            .iter()
            .position(|row| *row == Row::Layer(layer))
            .unwrap();
        assert_eq!(
            rows[at + 1..at + 3],
            [
                Row::LayerStep {
                    layer,
                    step: second_id
                },
                Row::LayerStep {
                    layer,
                    step: first_id
                }
            ]
        );

        // A step on the picture is a layer on top of every layer.
        let added = document.add_picture_step(operation("Curves"));
        let rows = on_screen(&document, &Row::Final, &folds);
        assert_eq!(rows[..2], [Row::Final, Row::Layer(added)]);

        // A second Stretch of an input runs after its first, so it is
        // listed right under the input's row.
        let stretches = &document.stage(StageKind::Stretch).steps;
        let own = stretches
            .iter()
            .position(|step| step.band.as_deref() == Some("ha"))
            .unwrap();
        let again = StepRecord::new(stretches[own].kind.clone()).for_band("ha");
        let again_id = again.id;
        document
            .insert_step(StageKind::Stretch, own + 1, again)
            .unwrap();
        let selected = Row::InputStep {
            channel: "ha".to_string(),
            step: again_id,
        };
        let rows = on_screen(&document, &selected, &folds);
        let head = rows
            .iter()
            .position(|row| *row == Row::Input("ha".to_string()))
            .unwrap();
        assert_eq!(rows[head + 1], selected);
    }

    #[test]
    fn the_stars_part_starts_open_and_can_be_folded() {
        let document = document(&["ha", "oiii", "sii", "ha@stars"]);
        let stars = Row::Input("ha@stars".to_string());
        let mut folds = TreeFolds::default();
        assert!(!folds.stars_folded);
        assert!(on_screen(&document, &Row::Final, &folds).contains(&stars));
        // Folding it is kept until it is opened again.
        folds.stars_folded = true;
        assert!(!on_screen(&document, &Row::Final, &folds).contains(&stars));
        // The stars' own bottom row says what it is.
        assert_eq!(stack_label("ha@stars"), "Stars from Ha");
        assert_eq!(
            stack_words(&document, "ha@stars"),
            "as the star removal took them out of Ha"
        );
    }
}
