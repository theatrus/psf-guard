//! The bar at the bottom of the inspector: what can be done with the
//! selected row as a whole, such as moving it, and a trash can that
//! removes it. It stays in place while the controls above it scroll, and
//! it is laid out the same way for every row.
//!
//! The trash can removes nothing by itself: the bar then asks, with the
//! row's name and what else the removal changes, until **Remove** or
//! **Cancel** is clicked.

use super::panes::{CONTROL, PANE, WARNING};
use super::top_bar::{icon, icon_button, tip, Look};
use super::{icons, Studio};
use crate::studio_model::{LayerRecord, LayerSource, Row, StageKind};
use gpui::{div, prelude::*, px, rgb, Context, Role};
use uuid::Uuid;

/// The trash can, and the button that removes the row.
const REMOVES: u32 = 0xe07a6e;
/// The ground of the button that removes the row.
const REMOVE: u32 = 0xa33a30;

/// What a click on one of the bar's buttons does.
type Change = Box<dyn Fn(&mut Studio)>;

/// One of the bar's buttons besides the arrows and the trash can.
struct Extra {
    id: &'static str,
    icon: &'static str,
    name: &'static str,
    what: &'static str,
    change: Change,
}

/// What the bar offers for the selected row.
struct RowBar {
    /// Moves the row up or down its list: `None` for a row with no other
    /// place to go.
    up: Option<Change>,
    down: Option<Change>,
    extras: Vec<Extra>,
    /// The row's own id, which [`Studio::confirm_remove`] is set to while
    /// the bar asks.
    id: Uuid,
    /// What the bar asks before it removes the row.
    question: String,
    remove: Change,
}

impl Studio {
    /// The bar for the selected row. `None` for a row that can be neither
    /// moved nor removed, such as the final picture or an input.
    pub(super) fn row_bar(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let bar = self.row_changes()?;
        let frame = div()
            .flex_none()
            .w_full()
            .p_2()
            .flex()
            .border_t_1()
            .border_color(rgb(CONTROL))
            .bg(rgb(PANE));
        if self.confirm_remove == Some(bar.id) {
            return Some(
                frame
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(WARNING))
                            .text_xs()
                            .child(bar.question),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                Self::changes("Remove", "row-remove-yes", cx, move |this| {
                                    this.confirm_remove = None;
                                    (bar.remove)(this);
                                })
                                .bg(rgb(REMOVE)),
                            )
                            .child(Self::changes("Cancel", "row-remove-no", cx, |this| {
                                this.confirm_remove = None;
                            })),
                    ),
            );
        }
        let id = bar.id;
        Some(
            frame
                .items_center()
                .gap_1()
                .child(Self::mover("row-up", icons::MOVE_UP, "Move up", bar.up, cx))
                .child(Self::mover(
                    "row-down",
                    icons::MOVE_DOWN,
                    "Move down",
                    bar.down,
                    cx,
                ))
                .children(bar.extras.into_iter().map(|extra| {
                    icon_button(extra.id, extra.icon, Look::Action, extra.name, extra.what)
                        .on_click(Self::clicked(cx, extra.change))
                }))
                .child(div().flex_1())
                .child(
                    div()
                        .id("row-remove")
                        .flex_none()
                        .size(px(28.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .cursor_pointer()
                        .role(Role::Button)
                        .aria_label("Remove")
                        .hover(|button| button.bg(rgb(CONTROL)))
                        .child(icon(icons::TRASH, REMOVES))
                        .tooltip(tip("Remove", "Asks first"))
                        .on_click(Self::clicked(
                            cx,
                            Box::new(move |this| this.confirm_remove = Some(id)),
                        )),
                ),
        )
    }

    /// A click that changes the document, then redraws.
    fn clicked(
        cx: &mut Context<Self>,
        change: Change,
    ) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
        cx.listener(move |this, _, _, cx| {
            this.open_menu = None;
            change(this);
            this.refresh_canvas();
            cx.stop_propagation();
            cx.notify();
        })
    }

    /// One of the two buttons the bar asks with, as wide as the other.
    fn changes(
        label: &'static str,
        id: &'static str,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        Self::act(label, id, false, cx, change)
            .flex_1()
            .text_center()
    }

    /// One of the bar's arrows, disabled for a row that cannot move.
    fn mover(
        id: &'static str,
        drawing: &'static str,
        name: &'static str,
        change: Option<Change>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        match change {
            Some(change) => {
                icon_button(id, drawing, Look::Action, name, "").on_click(Self::clicked(cx, change))
            }
            None => icon_button(id, drawing, Look::Disabled, name, "Nowhere to move"),
        }
    }

    /// What can be done with the selected row.
    fn row_changes(&self) -> Option<RowBar> {
        match &self.selected {
            Row::Layer(id) => Some(self.layer_changes(self.layer(*id)?)),
            Row::Mask(id) => self.mask_changes(*id),
            Row::InputStep { channel, step } => self.input_step_changes(channel, *step),
            Row::LayerStep { layer, step } => {
                let (layer, step) = (*layer, *step);
                let (_, record) = self.document.step(step)?;
                Some(RowBar {
                    up: None,
                    down: None,
                    extras: Vec::new(),
                    id: step,
                    question: format!(
                        "Remove {} from {}?",
                        record.kind.name(),
                        self.layer(layer)?.name
                    ),
                    remove: Box::new(move |this| {
                        this.document.remove_step(step);
                        this.select(Row::Layer(layer));
                    }),
                })
            }
            _ => None,
        }
    }

    /// What can be done with a layer or a group.
    fn layer_changes(&self, layer: &LayerRecord) -> RowBar {
        let id = layer.id;
        let is_group = layer.source == LayerSource::Group;
        let mut extras = Vec::new();
        if matches!(layer.source, LayerSource::Band { .. }) {
            let copy = layer.clone();
            extras.push(Extra {
                id: "layer-copy",
                icon: icons::DUPLICATE,
                name: "Duplicate",
                what: "",
                change: Box::new(move |this| this.duplicate_layer(&copy)),
            });
        }
        // A group goes into a new group while every layer in it stays
        // within the depth groups go to.
        let can_group = match layer.source {
            LayerSource::Group => self.document.clone().group_layer(id).is_ok(),
            LayerSource::Band { .. } => {
                self.document.ancestors(id).len() < crate::studio_model::MAX_GROUP_DEPTH
            }
            _ => false,
        };
        if can_group {
            extras.push(Extra {
                id: "layer-group",
                icon: icons::GROUP,
                name: "Group",
                what: "Put it in a new group",
                change: Box::new(move |this| {
                    if let Ok(group) = this.document.group_layer(id) {
                        this.selected = Row::Layer(group);
                    }
                }),
            });
        }
        if is_group {
            extras.push(Extra {
                id: "ungroup",
                icon: icons::UNGROUP,
                name: "Ungroup",
                what: "Keep its layers",
                change: Box::new(move |this| {
                    this.document.ungroup(id);
                    this.selected = Row::Final;
                }),
            });
        }
        let question = if is_group {
            let members = self.document.group_members(id).count();
            format!(
                "Remove {} and everything in it, {}?",
                layer.name,
                super::panes::counted(members, "layer")
            )
        } else {
            let clipped = self.clipped_to_layer(id);
            if clipped.is_empty() {
                format!("Remove {}?", layer.name)
            } else {
                format!("Remove {}? {}", layer.name, clipped_warning(&clipped))
            }
        };
        RowBar {
            up: Some(Box::new(move |this| {
                this.document.step_layer(id, true);
            })),
            down: Some(Box::new(move |this| {
                this.document.step_layer(id, false);
            })),
            extras,
            id,
            question,
            remove: Box::new(move |this| {
                if is_group {
                    this.remove_part(id);
                } else {
                    this.document.remove_layer(id);
                    this.selected = Row::Final;
                }
            }),
        }
    }

    /// Puts a copy of `layer` right above it and selects the copy.
    fn duplicate_layer(&mut self, layer: &LayerRecord) {
        let id = layer.id;
        let mut copy = layer.clone();
        copy.id = Uuid::new_v4();
        // The copy is a person's layer, not the palette's: the palette
        // fills each slot once.
        copy.slot = None;
        for step in &mut copy.steps {
            step.id = Uuid::new_v4();
        }
        let new = copy.id;
        let above = self
            .document
            .layers()
            .iter()
            .position(|layer| layer.id == id)
            .map_or(usize::MAX, |at| at + 1);
        if self.document.insert_layer(above, copy).is_ok() {
            self.selected = Row::Layer(new);
        }
    }

    /// What can be done with a mask that layers share.
    fn mask_changes(&self, id: Uuid) -> Option<RowBar> {
        let mask = self.document.mask(id)?;
        let users: Vec<String> = self
            .document
            .layers_using_mask(id)
            .map(|layer| layer.name.clone())
            .collect();
        let mut question = format!("Remove {}?", mask.name);
        if !users.is_empty() {
            question.push(' ');
            question.push_str(&mask_warning(&users));
        }
        Some(RowBar {
            up: None,
            down: None,
            extras: vec![Extra {
                id: "mask-copy",
                icon: icons::DUPLICATE,
                name: "Duplicate",
                what: "",
                change: Box::new(move |this| this.duplicate_mask(id)),
            }],
            id,
            question,
            remove: Box::new(move |this| {
                this.document.remove_mask(id);
                this.selected = Row::Final;
            }),
        })
    }

    /// What can be done with a step of the input `channel`.
    fn input_step_changes(&self, channel: &str, id: Uuid) -> Option<RowBar> {
        let (stage, step) = self.document.step(id)?;
        let mover = |later: bool| -> Option<Change> {
            let channel = channel.to_string();
            self.input_step_moves(stage, id, &channel)
                .then(|| -> Change {
                    Box::new(move |this| {
                        crate::studio_model::move_linear_step(
                            &mut this.document,
                            id,
                            &channel,
                            later,
                        );
                    })
                })
        };
        let after = Row::Input(channel.to_string());
        // The step every input shares, which an input without its own
        // follows.
        let shared = crate::studio_model::shared_step_of(&self.document, id)
            .filter(|_| step.band.as_deref() == Some(channel));
        let input = self.document.input_label(channel);
        Some(RowBar {
            // The tree lists the last step to run on top, so up is later.
            up: mover(true),
            down: mover(false),
            extras: Vec::new(),
            id,
            question: if shared.is_some() {
                format!(
                    "Remove the {} that is for {input} only? {input} then uses the settings that all inputs share.",
                    step.kind.name()
                )
            } else if step.band.is_none() {
                format!("Remove {} from every input?", step.kind.name())
            } else {
                format!("Remove {}?", step.kind.name())
            },
            remove: Box::new(move |this| {
                if let Some(shared) = shared {
                    this.remove_own_step(id, shared);
                } else {
                    this.document.remove_step(id);
                    this.select(after.clone());
                }
            }),
        })
    }

    /// Whether the input's step has another step of its stage to move past.
    fn input_step_moves(&self, stage: StageKind, id: Uuid, channel: &str) -> bool {
        let listed = crate::studio_model::input_steps(&self.document, channel);
        listed.iter().any(|step| step.id == id)
            && listed
                .iter()
                .filter(|other| {
                    self.document
                        .step(other.id)
                        .is_some_and(|(of, _)| of == stage)
                })
                .count()
                > 1
    }
}

/// What removing a mask that the layers `users` use changes.
fn mask_warning(users: &[String]) -> String {
    let one = users.len() == 1;
    format!(
        "{} it: {}. {} everywhere.",
        if one {
            "One layer uses"
        } else {
            "These layers use"
        },
        users.join(", "),
        if one {
            "That layer then shows"
        } else {
            "Those layers then show"
        },
    )
}

/// What removing a layer that the layers `users` are clipped to changes.
fn clipped_warning(users: &[String]) -> String {
    let one = users.len() == 1;
    format!(
        "{} clipped to it: {}. Its mask then no longer limits {}.",
        if one {
            "One layer is"
        } else {
            "These layers are"
        },
        users.join(", "),
        if one { "that layer" } else { "those layers" },
    )
}
