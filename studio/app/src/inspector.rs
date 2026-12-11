//! The right pane: the selected row's controls.
//!
//! The pane starts with the row's name and one line that says what the row
//! applies to: one input, every input, one layer, every layer beneath, or
//! the whole picture. The controls under it change that and nothing else.

use super::panes::{
    amount, amount_in, amount_range, is_drawn, mask_words, new_stretch, operation,
    output_stretch_step, stretch_settings, stretch_step, ADJUSTMENTS, MAX_SKY_FLOOR, PANE,
    STRETCHES,
};
use super::widgets::{column, group, ButtonRow, Panel};
use super::{SliderId, Studio, Tool};
use crate::image_steps::Accepts;
use crate::studio::MathField;
use crate::studio_model::InputName;
use crate::studio_model::{
    flow_operations, input_steps, layer_name, level_for_zoom, own_step_for_channel, BlendMode,
    ColorRange, CropRecord, LayerRecord, LayerSource, MaskRecord, MaskShape, Row, SharedMask,
    StageKind, StepKind, StepRecord,
};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, SharedString};
use uuid::Uuid;

/// The steps offered on the combined picture: the core crate's list, which
/// PSF Guard's web page offers too.
pub(super) const FINISH_STEPS: [(&str, Accepts); 16] = crate::studio_model::PICTURE_STEPS;

/// The label of a layer's or a step's opacity, as the core crate has it.
fn opacity_label() -> String {
    crate::studio_model::opacity_control().label
}

/// The label of one number of a mask by brightness, as the core crate has
/// it.
fn range_label(id: &str) -> String {
    crate::studio_model::control_label(&crate::studio_model::range_mask_controls(), id)
}

fn wrap() -> gpui::Div {
    div().flex().flex_wrap().gap_1()
}

/// What moving a layer does, under its Order buttons.
const LAYER_ORDER_HELP: &str = "A layer in a group moves among the group's layers; a group moves with its layers past the next layer or group. A row dragged onto a layer goes above it, or below it when dropped on the layer's lower half; dragged onto a group, it joins the group on top.";
/// What moving a step of an input does, under its Order buttons.
const STEP_ORDER_HELP: &str = "Moves the step past the one above or below it in this input's list. The steps run from the bottom of the list up, and the picture is prepared in that order. You can also drag a step onto another step of the same input.";

#[path = "inspect_controls.rs"]
mod inspect_controls;
#[path = "inspect_input.rs"]
mod inspect_input;
#[path = "inspect_step.rs"]
mod inspect_step;

impl Studio {
    /// The row's name, and what it applies to.
    fn title(
        name: impl Into<gpui::SharedString>,
        applies_to: impl Into<gpui::SharedString>,
    ) -> gpui::Div {
        column().child(name.into()).children(Self::help(applies_to))
    }

    /// Puts a new adjustment layer right above `layer`, in the group `layer`
    /// is in, and selects it.
    fn add_adjustment_above(&mut self, layer: Option<Uuid>, name: &str) {
        self.add_step_to(
            crate::studio_model::StepTarget::Beneath(None),
            operation(name, Accepts::Display),
            crate::studio_model::InHand::layer(layer),
        );
    }

    /// The menu that adds an adjustment. `add` is given the adjustment's
    /// name.
    fn adjustment_menu(
        &self,
        id: &'static str,
        label: &str,
        cx: &mut Context<Self>,
        add: impl Fn(&mut Self, &'static str) + Clone + 'static,
    ) -> gpui::Div {
        let picks = ADJUSTMENTS
            .iter()
            .enumerate()
            .map(|(index, (name, _))| {
                let (name, add) = (*name, add.clone());
                Self::pick(name, (id, index), false, cx, move |this| add(this, name))
            })
            .collect();
        self.menu(id, label, picks, cx)
    }

    /// The layer in hand: the selected layer, or the layer the selected
    /// edit belongs to. A new adjustment goes right above it.
    fn layer_in_hand(&self) -> Option<Uuid> {
        match &self.selected {
            Row::Layer(layer) | Row::LayerStep { layer, .. } => Some(*layer),
            _ => None,
        }
    }

    /// The part a new layer goes into: the selected group, or the group
    /// the selected layer is in. `None` puts it on top of every layer.
    pub(super) fn part_in_hand(&self) -> Option<Uuid> {
        let layer = self.layer(self.layer_in_hand()?)?;
        if layer.source == LayerSource::Group {
            Some(layer.id)
        } else {
            layer.group
        }
    }

    /// Adds an adjustment layer that holds `step` right above the layer in
    /// hand, in its group, or on top of every layer when no layer is
    /// selected, and selects it.
    fn add_step_layer(&mut self, step: StepRecord) {
        self.add_step_to(
            crate::studio_model::StepTarget::Beneath(None),
            step,
            crate::studio_model::InHand::layer(self.layer_in_hand()),
        );
    }

    /// The layers list's menu that adds an adjustment layer, in groups by
    /// what the step changes: tone, color, the range of an HDR picture, and
    /// the rest. It goes right above the selected layer, or on top of every
    /// layer when no layer is selected.
    pub(super) fn add_adjustment_picks(cx: &mut Context<Self>) -> Vec<super::widgets::Pick> {
        let mut picks = Vec::new();
        let mut index = 0usize;
        for (group, (heading, names)) in crate::studio_model::PICTURE_STEP_GROUPS.iter().enumerate()
        {
            picks.push(Self::pick_heading(
                *heading,
                ("add-adjustment-group", group),
            ));
            for name in names.iter().copied() {
                index += 1;
                // One of the canvas's own adjustments, or a step of the
                // whole picture, which starts with the core crate's
                // settings for its operation.
                if ADJUSTMENTS.iter().any(|(known, _)| *known == name) {
                    picks.push(Self::pick(
                        name,
                        ("add-adjustment", index),
                        false,
                        cx,
                        move |this| this.add_adjustment_above(this.layer_in_hand(), name),
                    ));
                    continue;
                }
                let accepts = FINISH_STEPS
                    .iter()
                    .find(|(known, _)| *known == name)
                    .map_or(Accepts::Display, |(_, accepts)| *accepts);
                picks.push(Self::pick(
                    name,
                    ("add-adjustment", index),
                    false,
                    cx,
                    move |this| this.add_step_layer(operation(name, accepts)),
                ));
            }
        }
        picks
    }

    /// The layers list's menu that adds a processing tool as an adjustment
    /// layer, right above the selected layer or on top of every layer.
    pub(super) fn add_tool_picks(cx: &mut Context<Self>) -> Vec<super::widgets::Pick> {
        Self::tool_picks("add-tool-layer", cx, |this, step| this.add_step_layer(step))
    }

    // ---- one inspector per kind of row ----------------------------------

    fn inspect_band_layer(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> AnyElement {
        let id = layer.id;
        let LayerSource::Band { band } = &layer.source else {
            return self.inspect_stars_layer(layer, cx);
        };
        let (hue, saturation, _) = self.layer_tone(layer.color.unwrap_or([1.0; 3]));
        let colored = layer.blend != BlendMode::Luminance;
        let inputs = self
            .showable()
            .into_iter()
            .enumerate()
            .map(|(index, channel)| {
                let on = channel == *band;
                Self::pick(
                    self.document.input_label(&channel),
                    ("layer-input", index),
                    on,
                    cx,
                    move |this| {
                        if let Some(layer) = this.document.layer_mut(id) {
                            layer.name =
                                layer_name(&channel, layer.color.unwrap_or([1.0; 3]), layer.blend);
                            layer.source = LayerSource::Band {
                                band: channel.clone(),
                            };
                        }
                    },
                )
            })
            .collect::<Vec<_>>();
        let copy = layer.clone();
        let stars: Vec<gpui::Div> = [
            self.group_star_stretch_block(layer, cx),
            self.star_reduction_block(layer, cx),
            self.star_catalog_color_block(layer, cx),
        ]
        .into_iter()
        .flatten()
        .collect();
        Panel::new()
            .child(Self::title(
                layer.name.clone(),
                "A layer of the picture: one input, in one color.",
            ))
            .group()
            .child(self.shows_block(
                "Only shows this layer's input, in gray, without its color, opacity or blend.",
                cx,
            ))
            .child(Self::field(
                "Input",
                self.menu("layer-input", "Input", inputs, cx),
            ))
            .children(self.second_stretch_block(layer, cx))
            .when(colored, |pane| {
                pane.named("Color")
                    .child(self.color_swatch_button(id, layer.color.unwrap_or([1.0; 3]), cx))
                    .child(self.labelled_slider(
                        format!("Hue {hue:.0}°"),
                        SliderId::Hue,
                        hue / 360.0,
                        cx,
                    ))
                    .child(self.labelled_slider(
                        format!("Saturation {:.0}%", saturation * 100.0),
                        SliderId::Saturation,
                        saturation,
                        cx,
                    ))
            })
            .named("Blending")
            .child(self.labelled_slider(
                format!("{} {:.0}%", opacity_label(), layer.opacity * 100.0),
                SliderId::Opacity,
                layer.opacity,
                cx,
            ))
            .child(self.blend_block(layer, cx))
            .when(!stars.is_empty(), |pane| pane.named("Stars").children(stars))
            .named("Mask")
            .child(self.mask_block(layer, cx))
            .child(self.shared_mask_block(layer, cx))
            .child(Self::field("Clipping", Self::act(
                if layer.clipped {
                    "Clipped to the layer beneath"
                } else {
                    "Not clipped"
                },
                "clipped",
                layer.clipped,
                cx,
                move |this| {
                    if let Some(layer) = this.document.layer_mut(id) {
                        layer.clipped = !layer.clipped;
                    }
                },
            )))
            .children(Self::help(
                "A clipped layer shows only inside the mask of the layer beneath it, and not at all while that layer is hidden.",
            ))
            .named("Add")
            .child(Self::field("Adjust", self.adjustment_menu(
                "adjust-own",
                "Add to this",
                cx,
                move |this, name| {
                    let step = operation(name, Accepts::Display);
                    let step_id = step.id;
                    if this.document.insert_layer_step(id, step).is_ok() {
                        this.selected = Row::LayerStep {
                            layer: id,
                            step: step_id,
                        };
                    }
                },
            )))
            .child(Self::field(
                "Tools",
                self.tool_menu("layer-tool", "Run a tool on this", cx, move |this, step| {
                    let step_id = step.id;
                    if this.document.insert_layer_step(id, step).is_ok() {
                        this.selected = Row::LayerStep {
                            layer: id,
                            step: step_id,
                        };
                    }
                }),
            ))
            .children(Self::help(
                "When the tools run, a tool here runs on this layer alone, after the layer's stretch and the edits before the tool. PSF Studio adds the stars that a star removal removes back right after the tool.",
            ))
            .named("Layer").child(Self::row_block(
                Some(self.order_block(id, cx)),
                [Some(Self::act(
                        "Duplicate",
                        "layer-copy",
                        false,
                        cx,
                        move |this| {
                            let mut copy = copy.clone();
                            copy.id = Uuid::new_v4();
                            // The copy is a person's layer, not the
                            // palette's: the palette fills each slot once.
                            copy.slot = None;
                            for step in &mut copy.steps {
                                step.id = Uuid::new_v4();
                            }
                            let new = copy.id;
                            let above = this
                                .document
                                .layers()
                                .iter()
                                .position(|layer| layer.id == id)
                                .map_or(usize::MAX, |at| at + 1);
                            if this.document.insert_layer(above, copy).is_ok() {
                                this.selected = Row::Layer(new);
                            }
                        },
                    )),
                    (self.document.ancestors(id).len() < crate::studio_model::MAX_GROUP_DEPTH)
                        .then(|| Self::act(
                            "Group",
                            "layer-group",
                            false,
                            cx,
                            move |this| {
                                if let Ok(group) = this.document.group_layer(id) {
                                    this.selected = Row::Layer(group);
                                }
                            },
                        )),
                    Some(self.remove_act(
                        id,
                        "Remove",
                        "layer-remove",
                        &self.clipped_to_layer(id),
                        cx,
                        move |this| {
                            this.document.remove_layer(id);
                            this.selected = Row::Final;
                        },
                    ))]
                .into_iter()
                .flatten()
                .collect(),
                LAYER_ORDER_HELP,
            ))
            .children(self.layer_remove_warning(id, cx))
            .into_any_element()
    }

    /// Buttons that move a layer, or a group with its members, one place
    /// up or down the stack, as the list shows it.
    /// The buttons that move a layer up or down among the layers.
    fn order_block(&self, id: Uuid, cx: &mut Context<Self>) -> ButtonRow {
        Self::actions()
            .child(Self::act("Move up", "layer-up", false, cx, move |this| {
                this.document.step_layer(id, true);
            }))
            .child(Self::act(
                "Move down",
                "layer-down",
                false,
                cx,
                move |this| {
                    this.document.step_layer(id, false);
                },
            ))
    }

    /// The last block of a row's inspector, the same for every row that
    /// can be moved or removed: the row's place in its list, then what can
    /// be done with the row as a whole, with **Remove** last. `order` are
    /// the buttons that move it, when it can move; `help` explains them.
    fn row_block(
        order: Option<ButtonRow>,
        actions: Vec<gpui::Stateful<gpui::Div>>,
        help: &'static str,
    ) -> gpui::Div {
        let moves = order.is_some();
        column()
            .children(order.map(|order| Self::field("Order", order)))
            .child(Self::actions().children(actions))
            .children(Self::help(help).filter(|_| moves))
    }

    /// The blend modes, with the layer's own marked.
    fn blend_block(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> gpui::Div {
        Self::field(
            crate::studio_model::control_label(&crate::studio_model::layer_controls(), "blend"),
            self.blend_menu(layer, cx),
        )
    }

    /// Whether the canvas shows the stack up to the selected layer, or
    /// only the selected layer.
    fn shows_block(&self, only_help: &'static str, cx: &mut Context<Self>) -> gpui::Div {
        let alone = self.alone;
        column()
            .child(Self::field(
                "Show",
                Self::choice_row()
                    .child(Self::act("Stack", "show-stack", !alone, cx, |this| {
                        this.alone = false
                    }))
                    .child(Self::act("Only", "show-alone", alone, cx, |this| {
                        this.alone = true
                    })),
            ))
            .children(Self::help(only_help))
    }

    /// The buttons that move an input's step past the step after or before
    /// it in the input's list, up or down as the tree lists them, among the steps of its stage: a tool, the
    /// background extraction or a deconvolution among those, a stretch
    /// among the stretches. The store runs them in that order.
    fn linear_order_block(
        &self,
        step: &StepRecord,
        channel: &str,
        cx: &mut Context<Self>,
    ) -> Option<ButtonRow> {
        let listed = crate::studio_model::input_steps(&self.document, channel);
        let stage = self.document.step(step.id).map(|(stage, _)| stage)?;
        let in_stage = listed
            .iter()
            .filter(|other| {
                self.document
                    .step(other.id)
                    .is_some_and(|(other_stage, _)| other_stage == stage)
            })
            .count();
        // A step alone in its stage has nowhere to go.
        if in_stage < 2 || !listed.iter().any(|other| other.id == step.id) {
            return None;
        }
        let id = step.id;
        let mut mover = |label: &'static str, key: &'static str, later: bool| {
            let channel = channel.to_string();
            Self::act(label, key, false, cx, move |this| {
                crate::studio_model::move_linear_step(&mut this.document, id, &channel, later);
            })
        };
        // The tree lists the last step to run on top, so up is later.
        let (up, down) = (
            mover("Move up", "linear-later", true),
            mover("Move down", "linear-earlier", false),
        );
        Some(Self::actions().child(up).child(down))
    }

    /// The Star reduction slider, for a layer that shows stars a tool took
    /// out of an input, or a group with such layers.
    fn star_reduction_block(
        &self,
        layer: &LayerRecord,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let is_stars = |layer: &LayerRecord| matches!(&layer.source, LayerSource::Band { band } if band.is_stars());
        let group = matches!(layer.source, LayerSource::Group);
        let shows_stars = if group {
            self.document.group_members(layer.id).any(is_stars)
        } else {
            is_stars(layer)
        };
        if !shows_stars {
            return None;
        }
        let from_group = (!group && layer.star_reduction == 0.0)
            .then(|| {
                self.document
                    .layers()
                    .iter()
                    .find(|other| Some(other.id) == layer.group)
                    .map(|group| group.star_reduction)
            })
            .flatten()
            .filter(|amount| *amount > 0.0);
        let help = if group {
            "Makes the group's stars smaller: at 100% each star is drawn at about half its size, bright cores are dimmed more than faint stars, and the faintest stars fade out. PSF Studio reduces the stars of its layers together, so their colors are kept. Each new amount works out the reduced stars from the whole image, which takes a moment."
        } else {
            "Makes this layer's stars smaller: at 100% each star is drawn at about half its size, bright cores are dimmed more than faint stars, and the faintest stars fade out. Above 0%, this layer's amount is used in place of its group's. Each new amount works out the reduced stars from the whole image, which takes a moment."
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(self.labelled_slider(
                    format!("Star reduction {:.0}%", layer.star_reduction * 100.0),
                    SliderId::StarReduction,
                    layer.star_reduction,
                    cx,
                ))
                .children(from_group.map(|amount| {
                    Self::note(format!(
                        "Reduced {:.0}% with the group's other stars.",
                        amount * 100.0
                    ))
                }))
                .children(Self::help(help)),
        )
    }

    /// The Catalog color slider, for a layer that shows the stars a tool
    /// took out of one input.
    fn star_catalog_color_block(
        &self,
        layer: &LayerRecord,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !matches!(&layer.source, LayerSource::Band { band } if band.is_stars()) {
            return None;
        }
        use crate::studio_model::StarCatalogChange;
        let most = crate::studio_model::STAR_CATALOG_COLOR_MOST;
        let id = layer.id;
        let current = layer.star_catalog_change;
        let choice = |change: StarCatalogChange, key: &'static str, cx: &mut Context<Self>| {
            Self::act(change.label(), key, current == change, cx, move |this| {
                if let Some(layer) = this.document.layer_mut(id) {
                    layer.star_catalog_change = change;
                }
            })
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(self.labelled_slider(
                    format!("Catalog color {:.2}", layer.star_catalog_color),
                    SliderId::StarCatalogColor,
                    layer.star_catalog_color / most,
                    cx,
                ))
                .child(Self::field(
                    "Changes",
                    Self::choice_row()
                        .child(choice(StarCatalogChange::Hue, "catalog-change-hue", cx))
                        .child(choice(
                            StarCatalogChange::HueAndBrightness,
                            "catalog-change-brightness",
                            cx,
                        )),
                ))
                .children(Self::help(
                    "Draws each star in the color the Gaia catalog measured for it. Use it for stars taken from one channel, such as H-alpha, and set this layer's color to white. At 0 the stars keep the layer's color, 1 is the measured color, and a higher setting strengthens it. With Hue, each star keeps its brightness. With Hue and brightness, a red or blue star loses some light and looks darker than a white one. The catalog lists stars to magnitude 15; a fainter star takes the typical color of the listed stars. Catalog color needs the picture's plate solve and the Gaia photometry catalog: install the catalog in Settings, under Catalogs and models, then click Run tools. Each new amount works out the colors from the whole image, which takes a moment.",
                )),
        )
    }

    fn inspect_group(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> AnyElement {
        let id = layer.id;
        let members = self.document.group_members(id).count();
        let (pass_through, clipped) = (layer.pass_through, layer.clipped);
        // A group goes into a new group while every layer in it stays
        // within the depth groups go to.
        let can_nest = {
            let mut trial = self.document.clone();
            trial.group_layer(id).is_ok()
        };
        let stars: Vec<gpui::Div> = [
            self.group_star_stretch_block(layer, cx),
            self.star_reduction_block(layer, cx),
        ]
        .into_iter()
        .flatten()
        .collect();
        Panel::new()
            .child(Self::title(
                layer.name.clone(),
                format!(
                    "A group of {}. Its layers blend together on their own, then with the layers beneath as one layer.",
                    super::panes::counted(members, "layer")
                ),
            ))
            .group()
            .child(self.shows_block(
                "Only shows the group's layers blended together, in color, without the layers beneath.",
                cx,
            ))
            .children(Self::help(
                "Drag a layer onto the group, or into the gap under one of its layers, to add it. Drag it out to remove it.",
            ))
            .named("Blending")
            .child(self.labelled_slider(
                format!("{} {:.0}%", opacity_label(), layer.opacity * 100.0),
                SliderId::Opacity,
                layer.opacity,
                cx,
            ))
            .child(self.blend_block(layer, cx))
            .child(Self::field("Its layers", Self::act(
                if pass_through {
                    "Pass through"
                } else {
                    "Blend together first"
                },
                "pass-through",
                pass_through,
                cx,
                move |this| {
                    if let Some(group) = this.document.layer_mut(id) {
                        group.pass_through = !pass_through;
                    }
                },
            )))
            .children(Self::help(
                "Passing through, each layer blends straight onto the layers beneath the group, as if it were not grouped; the group's opacity and masks still limit each one, and its own adjustments do not apply.",
            ))
            .group()
            .child(self.palette_block(Some(id), cx))
            .children(self.stretch_place_block(layer, cx))
            .children(self.second_stretch_block(layer, cx))
            .when(!stars.is_empty(), |pane| pane.named("Stars").children(stars))
            .named("Mask")
            .child(self.mask_block(layer, cx))
            .child(self.shared_mask_block(layer, cx))
            .child(Self::field("Clipping", Self::act(
                if clipped { "Clipped" } else { "Not clipped" },
                "group-clipped",
                clipped,
                cx,
                move |this| {
                    if let Some(group) = this.document.layer_mut(id) {
                        group.clipped = !clipped;
                    }
                },
            )))
            .children(Self::help(
                "A clipped group shows only inside the mask of the layer beneath it, and not at all while that layer is hidden.",
            ))
            .named("Add")
            .child(Self::field("Adjust", self.adjustment_menu(
                "adjust-own",
                "Add to this",
                cx,
                move |this, name| {
                    let step = operation(name, Accepts::Display);
                    let step_id = step.id;
                    if this.document.insert_layer_step(id, step).is_ok() {
                        this.selected = Row::LayerStep {
                            layer: id,
                            step: step_id,
                        };
                    }
                },
            )))
            .named("Group").child(Self::row_block(
                Some(self.order_block(id, cx)),
                [
                    Some(Self::act("Ungroup", "ungroup", false, cx, move |this| {
                        this.document.ungroup(id);
                        this.selected = Row::Final;
                    })),
                    can_nest.then(|| {
                        Self::act("Group", "group-group", false, cx, move |this| {
                            if let Ok(group) = this.document.group_layer(id) {
                                this.selected = Row::Layer(group);
                            }
                        })
                    }),
                    Some(Self::act(
                        "Remove with its layers",
                        "part-delete",
                        false,
                        cx,
                        move |this| this.remove_part(id),
                    )),
                ]
                .into_iter()
                .flatten()
                .collect(),
                LAYER_ORDER_HELP,
            ))
            .children(Self::help(
                "Ungrouping keeps the layers where they are and removes the group's own mask and adjustments.",
            ))
            .into_any_element()
    }

    /// Which shared mask a layer is behind, and whether it shows where the
    /// mask is strong or weak. The mask itself is changed on its own row.
    fn shared_mask_block(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> gpui::Div {
        let id = layer.id;
        let used = match &layer.mask {
            Some(MaskRecord::Shared { mask, inverted }) => Some((*mask, *inverted)),
            _ => None,
        };
        let painted = matches!(layer.mask, Some(MaskRecord::Painted(_)));
        let masks = self
            .document
            .masks()
            .iter()
            .enumerate()
            .map(|(index, mask)| {
                let mask_id = mask.id;
                let on = used.is_some_and(|(used, _)| used == mask_id);
                Self::pick(
                    mask.name.clone(),
                    ("layer-mask", index),
                    on,
                    cx,
                    move |this| {
                        this.document
                            .set_layer_shared_mask(id, (!on).then_some((mask_id, false)));
                    },
                )
            })
            .collect::<Vec<_>>();
        let first_input = self.document.channels().into_iter().next();
        column()
            .child(Self::heading("Computed from inputs"))
            .child(Self::field(
                "Use",
                self.menu("layer-mask", "None", masks, cx),
            ))
            .child(Self::field("", Self::actions().child(Self::act(
                "New mask for this layer",
                "layer-mask-new",
                false,
                cx,
                move |this| {
                    let Some(input) = first_input.clone() else {
                        return;
                    };
                    let mask = this.document.add_mask(SharedMask::new(vec![input]));
                    this.document.set_layer_shared_mask(id, Some((mask, false)));
                    this.selected = Row::Mask(mask);
                },
            ))))
            .children(Self::help(
                "Use chooses one of the picture's computed masks for this layer. New mask for this layer adds a computed mask, puts this layer behind it, and selects the mask so you can edit its pixel math. To add a mask that no layer uses yet, click New mask under Masks in the left panel. Several layers can use the same mask, or its inverse.",
            ))
            .when(painted || layer.painted_too.is_some(), |pane| {
                pane.children(Self::help(
                    "This layer also has a painted mask. The layer shows only where both masks allow it.",
                ))
            })
            .when_some(used, |pane, (mask, inverted)| {
                let set = move |this: &mut Self, inverted: bool| {
                    this.document
                        .set_layer_shared_mask(id, Some((mask, inverted)));
                };
                pane.child(Self::field(
                    "Shows where",
                    Self::choice_row()
                        .child(Self::act(
                            "Strong",
                            "mask-strong",
                            !inverted,
                            cx,
                            move |this| set(this, false),
                        ))
                        .child(Self::act(
                            "Weak",
                            "mask-weak",
                            inverted,
                            cx,
                            move |this| set(this, true),
                        )),
                ))
                .child(Self::field(
                    "",
                    Self::actions().child(Self::act("Edit mask", "mask-edit", false, cx, move |this| {
                        this.selected = Row::Mask(mask)
                    })),
                ))
                .children(Self::help(
                    "Strong shows this layer where the mask is white. Weak uses the inverse, and shows the layer where the mask is black. Edit mask selects the mask, where you can change its pixel math and touch it up.",
                ))
            })
            .child(Self::heading("By brightness"))
            .child(self.range_block(&layer.mask, cx))
            .when(
                matches!(
                    layer.mask,
                    Some(MaskRecord::Shared { .. } | MaskRecord::Painted(_))
                ),
                |pane| {
                    pane.child(Self::note(
                        "Not available while this layer has another mask. Click Remove mask first.",
                    ))
                },
            )
            .when(layer.mask.is_some(), |pane| {
                pane.child(Self::actions().child(Self::act(
                    "Remove mask",
                    "layer-unmask",
                    false,
                    cx,
                    move |this| {
                        if let Some(layer) = this.document.layer_mut(id) {
                            layer.mask = None;
                        }
                    },
                )))
                .children(Self::help(
                    "Remove mask takes this layer out from behind its mask, so the layer applies everywhere. A computed mask stays in the picture for other layers.",
                ))
            })
    }

    /// A Remove button for the mask or the layer `id`. With no `users` the
    /// click removes it at once. Otherwise the click only asks: the
    /// inspector then shows [`Self::remove_warning`], and nothing is
    /// removed until Remove anyway.
    fn remove_act(
        &self,
        id: Uuid,
        label: &'static str,
        element: &'static str,
        users: &[String],
        cx: &mut Context<Self>,
        remove: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        if users.is_empty() {
            return Self::act(label, element, false, cx, remove);
        }
        let asked = self.confirm_remove == Some(id);
        Self::act(label, element, asked, cx, move |this| {
            this.confirm_remove = (!asked).then_some(id);
        })
    }

    /// What is shown once Remove is clicked on the mask or the layer `id`
    /// while `users` use it: `warning`, which lists them and what happens
    /// to them, with Remove anyway and Cancel. `None` until Remove is
    /// clicked.
    fn remove_warning(
        &self,
        id: Uuid,
        users: &[String],
        warning: String,
        cx: &mut Context<Self>,
        remove: impl Fn(&mut Self) + 'static,
    ) -> Option<gpui::Div> {
        (!users.is_empty() && self.confirm_remove == Some(id)).then(|| {
            column()
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(super::panes::WARNING))
                        .text_xs()
                        .child(warning),
                )
                .child(
                    Self::actions()
                        .child(Self::act(
                            "Remove anyway",
                            "remove-anyway",
                            false,
                            cx,
                            move |this| {
                                this.confirm_remove = None;
                                remove(this);
                            },
                        ))
                        .child(Self::act("Cancel", "remove-cancel", false, cx, |this| {
                            this.confirm_remove = None;
                        })),
                )
        })
    }

    /// The layers clipped to the layer `id`, by name: they show only inside
    /// its mask.
    fn clipped_to_layer(&self, id: Uuid) -> Vec<String> {
        self.document
            .layers()
            .iter()
            .filter(|other| {
                crate::studio_model::clip_base(&self.document, other.id)
                    .is_some_and(|base| base.id == id)
            })
            .map(|other| other.name.clone())
            .collect()
    }

    /// The warning for removing the layer `id` while layers are clipped to
    /// it, once Remove is clicked.
    fn layer_remove_warning(&self, id: Uuid, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let users = self.clipped_to_layer(id);
        self.remove_warning(id, &users, Self::clipped_warning(&users), cx, move |this| {
            this.document.remove_layer(id);
            this.selected = Row::Final;
        })
    }

    /// What Remove shows before it removes a layer that others are clipped
    /// to.
    fn clipped_warning(users: &[String]) -> String {
        format!(
            "{} clipped to this layer: {}. If you remove this layer, {} no longer limited by its mask.",
            if users.len() == 1 { "One layer is" } else { "These layers are" },
            users.join(", "),
            if users.len() == 1 { "that layer is" } else { "those layers are" },
        )
    }

    /// A shared mask as pixel math: the expression, which a click turns
    /// into a field to change it.
    pub(super) fn mask_math_field(&self, id: Uuid, cx: &mut Context<Self>) -> gpui::Div {
        let Some(mask) = self.document.mask(id) else {
            return column();
        };
        self.math_field(
            MathField::Mask(id),
            "mask-math",
            mask.pixel_math(),
            Some("This expression sets the mask at each pixel, from 0 to 1, before Reach, Grow and Smoothing apply. Enter an input by its name, such as Ha or OIII. ~x means 1 - x, and ^ raises a value to a power. You can use min, max, mean, iif(condition, then, otherwise), rescale(x, low, high) and mtf(midtones, x). For a mask by color, hue(r, g, b) is a color's place on the color wheel in degrees and saturation(r, g, b) is how far it is from gray; near_hue(h, center, width, feather) and within(x, low, high, feather) are 1 inside a range and fade to 0 past it. To reuse part of an expression, name it on a line of its own, such as m = OIII ^ ~OIII, and then enter the name on a later line. A mask can read up to eight inputs."),
            cx,
        )
    }

    /// The press handler for the character at `at` of the expression
    /// `field`. A press moves the cursor to before that character, or
    /// with Shift extends the selection to there. A double press selects
    /// the word there, and a triple press the line. When the expression
    /// is not being edited, the press starts an edit of `source` first.
    fn math_press(field: MathField, source: String, at: usize, cx: &mut Context<Self>) -> Press {
        Box::new(
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                use super::math_editor::{MathEdit, Move};
                if this
                    .mask_math
                    .as_ref()
                    .is_none_or(|edit| edit.field != field)
                {
                    this.mask_math = Some(MathEdit::new(field, &source));
                }
                if let Some(edit) = this.mask_math.as_mut() {
                    match event.click_count {
                        2 => edit.select_word(at),
                        3 => edit.select_line(at),
                        _ => edit.go(Move::Place(at), event.modifiers.shift),
                    }
                }
                let focus = this
                    .mask_math_focus
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
                focus.focus(window, cx);
                cx.stop_propagation();
                cx.notify();
            }),
        )
    }

    /// The handler of a mouse move over the character at `at` of the
    /// expression `field`. A move with the left button down extends the
    /// selection to that character.
    fn math_drag(field: MathField, at: usize, cx: &mut Context<Self>) -> Drag {
        Box::new(
            cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(gpui::MouseButton::Left) {
                    return;
                }
                if let Some(edit) = this.mask_math.as_mut().filter(|edit| edit.field == field) {
                    edit.go(super::math_editor::Move::Place(at), true);
                    cx.stop_propagation();
                    cx.notify();
                }
            }),
        )
    }

    /// Pixel math a person reads and changes: `written`, which a click
    /// turns into an editor. The text is colored by what each part is, the
    /// arrow keys move in it, and the name being typed is offered in full:
    /// Tab takes the offer marked, and the up and down arrows mark another.
    /// Return applies what is typed to `field`; what is wrong with it
    /// shows under the editor, and nothing changes.
    pub(super) fn math_field(
        &self,
        field: MathField,
        id: &'static str,
        written: String,
        help: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use super::math_editor::{MathEdit, Shown};
        let inputs = self.document.channels();
        let color = |kind: Shown| match kind {
            Shown::Number => super::panes::MATH_NUMBER,
            Shown::Input => super::panes::MATH_INPUT,
            Shown::Beneath => super::panes::MATH_BENEATH,
            Shown::Function => super::panes::MATH_FUNCTION,
            Shown::Wrong => super::panes::MATH_WRONG,
            Shown::Mark => super::panes::QUIET,
            Shown::Named | Shown::Space | Shown::Cursor => super::panes::TEXT,
        };
        // The text in its colors, wrapping between its parts.
        // The text in its colors, a row for each line. Each character is a
        // part of its own, so a press on one puts the cursor before it, and
        // a press past the end of a line puts the cursor at the line's end.
        // A press on an expression that is not being edited starts the edit
        // with the cursor there.
        let source = written.clone();
        let colored = |edit: &MathEdit, cursor: bool, cx: &mut Context<Self>| {
            let press =
                |at: usize, cx: &mut Context<Self>| Self::math_press(field, source.clone(), at, cx);
            // A move of the mouse with its button down extends the
            // selection to the character under the pointer.
            let drag = |at: usize, cx: &mut Context<Self>| Self::math_drag(field, at, cx);
            let selection = edit.selection().filter(|_| cursor);
            let selected =
                |at: usize| selection.is_some_and(|(start, end)| start <= at && at < end);
            let mut rows = div().flex().flex_col().text_xs();
            // The place in the text of the next character drawn.
            let mut at = 0;
            for stretches in edit.lines(&inputs) {
                // A line with nothing on it keeps its height.
                let mut line = div().flex().flex_wrap().min_h(px(15.0));
                for (text, kind) in stretches {
                    if kind == Shown::Cursor {
                        if cursor {
                            line = line
                                .child(div().w(px(1.0)).h(px(13.0)).bg(rgb(super::panes::TEXT)));
                        }
                        continue;
                    }
                    for character in text.chars() {
                        // A space keeps its width in a row of parts.
                        let drawn = if character == ' ' {
                            "\u{a0}".to_string()
                        } else {
                            character.to_string()
                        };
                        line = line.child(
                            div()
                                .text_color(rgb(color(kind)))
                                .when(selected(at), |part| part.bg(rgb(super::panes::SELECTED)))
                                .child(drawn)
                                .on_mouse_down(gpui::MouseButton::Left, press(at, cx))
                                .on_mouse_move(drag(at, cx)),
                        );
                        at += 1;
                    }
                }
                // Past the line's last character: its end.
                rows = rows.child(
                    line.on_mouse_down(gpui::MouseButton::Left, press(at, cx))
                        .on_mouse_move(drag(at, cx)),
                );
                // The line break.
                at += 1;
            }
            rows
        };
        let Some(edit) = self.mask_math.clone().filter(|edit| edit.field == field) else {
            let shown = MathEdit::new(field, &written);
            return column()
                .child(
                    div()
                        .id(id)
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(super::panes::CONTROL))
                        .cursor_text()
                        .child(colored(&shown, false, cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let focus = this
                                .mask_math_focus
                                .get_or_insert_with(|| cx.focus_handle())
                                .clone();
                            this.mask_math = Some(MathEdit::new(field, &written));
                            focus.focus(window, cx);
                            cx.notify();
                        })),
                )
                .children(help.and_then(|help| {
                    Self::help(format!("Click the expression to edit it. {help}"))
                }));
        };
        let label = |input: &str| self.document.input_label(input);
        let offered = edit.completions(&inputs, &label);
        let chosen = edit.chosen.min(offered.len().saturating_sub(1));
        let mut editing = div()
            .id("math-field")
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(super::panes::CONTROL))
            .border_1()
            .border_color(rgb(super::panes::SELECTED))
            .cursor_text()
            .child(colored(&edit, true, cx));
        if let Some(focus) = &self.mask_math_focus {
            editing = editing.track_focus(focus);
        }
        let editing =
            editing.on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                let keystroke = &event.keystroke;
                let inputs = this.document.channels();
                let labels: Vec<String> = inputs
                    .iter()
                    .map(|input| this.document.input_label(input))
                    .collect();
                let Some(edit) = this.mask_math.as_mut() else {
                    return;
                };
                let label = |input: &str| {
                    inputs
                        .iter()
                        .position(|known| known == input)
                        .map_or_else(|| input.to_string(), |at| labels[at].clone())
                };
                let offered = edit.completions(&inputs, &label);
                let command = keystroke.modifiers.secondary(cx);
                let shift = keystroke.modifiers.shift;
                use super::math_editor::Move;
                match keystroke.key.as_str() {
                    "a" if command => edit.select_all(),
                    "c" if command => {
                        if let Some(text) = edit.selected() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        }
                    }
                    "x" if command => {
                        if let Some(text) = edit.cut() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        }
                    }
                    "z" if command && shift => {
                        edit.redo();
                    }
                    "y" if command => {
                        edit.redo();
                    }
                    "z" if command => {
                        edit.undo();
                    }
                    "v" if command => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                            edit.insert(&text);
                        }
                    }
                    "backspace" => edit.backspace(keystroke.modifiers.alt || command),
                    "delete" => edit.delete(),
                    "left" if command => edit.go(Move::Jump(false), shift),
                    "right" if command => edit.go(Move::Jump(true), shift),
                    "left" => edit.go(Move::Step(-1), shift),
                    "right" => edit.go(Move::Step(1), shift),
                    "home" => edit.go(Move::Jump(false), shift),
                    "end" => edit.go(Move::Jump(true), shift),
                    // The arrows mark another suggestion; with Shift they
                    // extend the selection, as they do with none listed.
                    "down" if !offered.is_empty() && !shift => {
                        edit.chosen = (edit.chosen + 1) % offered.len();
                    }
                    "up" if !offered.is_empty() && !shift => {
                        edit.chosen = (edit.chosen + offered.len() - 1) % offered.len();
                    }
                    "down" => edit.go(Move::Line(true), shift),
                    "up" => edit.go(Move::Line(false), shift),
                    // Return applies; with Shift or Option it starts a
                    // new line.
                    "enter" if keystroke.modifiers.shift || keystroke.modifiers.alt => {
                        edit.insert("\n");
                    }
                    "tab" => {
                        if let Some(offer) =
                            offered.get(edit.chosen.min(offered.len().saturating_sub(1)))
                        {
                            edit.accept(offer);
                        }
                    }
                    "enter" => {
                        let (field, source) = (edit.field, edit.text());
                        let applied = match field {
                            MathField::Mask(mask) => {
                                this.document.set_mask_expression(mask, &source)
                            }
                            MathField::Step(step, channel) => {
                                this.document.set_pixel_math(step, channel, &source)
                            }
                        };
                        match applied {
                            Ok(()) => {
                                this.mask_math = None;
                                this.refresh_canvas();
                            }
                            Err(reason) => {
                                if let Some(edit) = this.mask_math.as_mut() {
                                    edit.problem = Some(reason);
                                }
                            }
                        }
                    }
                    "escape" => this.mask_math = None,
                    _ => match &keystroke.key_char {
                        Some(letters) if !command && !keystroke.modifiers.control => {
                            edit.insert(letters);
                        }
                        _ => return,
                    },
                }
                cx.stop_propagation();
                cx.notify();
            }));
        // What the name being typed could be, the one Tab takes marked.
        let offers = offered.into_iter().enumerate().map(|(at, offer)| {
            let taken = offer.clone();
            div()
                .id(("math-offer", at))
                .px_2()
                .rounded_sm()
                .text_xs()
                .when(at == chosen, |row| row.bg(rgb(super::panes::SELECTED)))
                .hover(|row| row.bg(rgb(super::panes::CONTROL)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(offer.shown.clone())
                        .child(
                            div()
                                .text_color(rgb(super::panes::QUIET))
                                .child(offer.note.clone()),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(edit) = this.mask_math.as_mut() {
                        edit.accept(&taken);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
        });
        column()
            .child(editing)
            .children(offers)
            .children(edit.problem.clone().map(|problem| {
                div()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(super::panes::WARNING))
                    .text_xs()
                    .child(problem)
            }))
            .child(Self::note(
                "Press Return to apply or Esc to cancel. Press Shift-Return to start a new line, and Tab to accept the highlighted suggestion. Click in the text to move the cursor, and drag to select text. Undo and Redo apply to the text until you press Return.".to_string(),
            ))
            .children(help.and_then(Self::help))
    }

    /// A Pixel math step's controls: one expression for red, green and
    /// blue or one for each, and the expressions.
    pub(super) fn pixel_math_controls(
        &self,
        step: Uuid,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let split = crate::studio_model::pixel_math_is_split(settings);
        let settings = crate::studio_model::filled_settings(
            crate::studio_model::step_operations::PIXEL_MATH,
            settings,
        );
        let choose = move |this: &mut Self, split: bool| {
            if let Err(reason) = this.document.set_pixel_math_split(step, split) {
                this.say(&reason);
            }
            this.mask_math = None;
        };
        let mut block = column().child(
            Self::choice_row()
                .child(Self::act(
                    "One for RGB",
                    "math-one",
                    !split,
                    cx,
                    move |this| choose(this, false),
                ))
                .child(Self::act("Split", "math-split", split, cx, move |this| {
                    choose(this, true)
                })),
        );
        let fields: &[(&'static str, &str, &'static str)] = if split {
            &[
                ("red", "Red", "math-red"),
                ("green", "Green", "math-green"),
                ("blue", "Blue", "math-blue"),
            ]
        } else {
            &[(
                crate::studio_model::PIXEL_MATH_RGB,
                "Red, green and blue",
                "math-rgb",
            )]
        };
        for (channel, label, id) in fields {
            let written = settings[*channel].as_str().unwrap_or_default().to_string();
            block = block
                .child(Self::heading(label.to_string()))
                .child(self.math_field(MathField::Step(step, channel), id, written, None, cx));
        }
        // Canned expressions to start from, for the inputs the picture has.
        let templates = self.document.pixel_math_templates();
        block = block
            .child(Self::heading("Templates"))
            .child(Self::actions().children(templates.into_iter().enumerate().map(
                |(at, template)| {
                    let name = template.name;
                    Self::act(name, ("math-template", at), false, cx, move |this| {
                        if let Err(reason) = this.document.use_pixel_math_template(step, name) {
                            this.say(&reason);
                        }
                        this.mask_math = None;
                    })
                    .tooltip(super::top_bar::tip(name, template.does))
                },
            )))
            .children(Self::help(
                "Click a template to replace the expressions shown with its own. Most templates reproduce another adjustment as an expression, so you can change its numbers. Hold the pointer over a template to see what it does.",
            ));
        let rescales = crate::studio_model::pixel_math_rescales(&settings);
        let result = move |this: &mut Self, rescale: bool| {
            if let Err(reason) = this.document.set_pixel_math_rescale(step, rescale) {
                this.say(&reason);
            }
        };
        block = block
            .child(Self::field("Result",
                Self::choice_row()
                    .child(Self::act("As computed", "math-computed", !rescales, cx, move |this| {
                        result(this, false)
                    }))
                    .child(Self::act("Rescale", "math-rescale", rescales, cx, move |this| {
                        result(this, true)
                    })),
            ))
            .children(Self::help(
                "As computed keeps each value the expression produces. In an HDR picture, values above white use the headroom. PSF Studio clips values above the picture's peak (white in an SDR picture) when it finishes the picture. Rescale scales a result that goes outside that range back into it, in proportion. To do this, PSF Studio measures the lowest and highest values over the whole picture. The measurement takes a few seconds after each change to this layer or to the layers beneath it, and the canvas shows the unscaled result until the measurement finishes. Rescale does not change a result that is already within the range.",
            ));
        block.children(Self::help(
            "Choose One for RGB to enter one expression that PSF Studio applies to red, green and blue in turn; in it, t is the current channel of the picture beneath this layer. Choose Split to enter a separate expression for each channel. PSF Studio keeps what you entered in both. r, g and b are the red, green and blue of the picture beneath this layer, and l is its luminance. An input name, such as Ha or OIII, is that input after its own Stretch step, wherever its layers are. ~x means 1 - x, and ^ raises a value to a power. You can use min, max, mean, iif(condition, then, otherwise), rescale(x, low, high) and mtf(midtones, x). To reuse part of an expression, name it on a line of its own, such as m = OIII ^ ~OIII, and then enter the name on a later line. A layer can read up to eight inputs. Opacity and masks limit this layer as they limit any adjustment. Click an expression to edit it.",
        ))
    }

    /// A shared mask's controls: what it is computed from, how far it
    /// reaches, and its touch-ups.
    fn inspect_mask(&self, id: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let Some(mask) = self.document.mask(id) else {
            return Self::note("This mask is gone.").into_any_element();
        };
        let users: Vec<String> = self
            .document
            .layers_using_mask(id)
            .map(|layer| match &layer.mask {
                Some(MaskRecord::Shared { inverted: true, .. }) => {
                    format!("{} (where weak)", layer.name)
                }
                _ => layer.name.clone(),
            })
            .collect();
        let chosen = mask.inputs.clone();
        let inputs = self
            .document
            .channels()
            .into_iter()
            .enumerate()
            .map(|(index, channel)| {
                let on = chosen.contains(&channel);
                let chosen = chosen.clone();
                Self::act(
                    self.document.input_label(&channel),
                    ("mask-input", index),
                    on,
                    cx,
                    move |this| {
                        let mut inputs = chosen.clone();
                        if on && inputs.len() > 1 {
                            inputs.retain(|input| *input != channel);
                        } else if !on {
                            // A mask reads eight inputs at most: a ninth
                            // replaces the input chosen first.
                            if inputs.len() >= SharedMask::MAX_INPUTS {
                                inputs.remove(0);
                            }
                            inputs.push(channel.clone());
                        }
                        if let Some(mask) = this.document.mask_mut(id) {
                            mask.name = SharedMask::name_for(&inputs);
                            mask.inputs = inputs;
                            // The inputs chosen here are multiplied; pixel
                            // math that named others no longer applies.
                            mask.expression = None;
                            // A mask a person changed is theirs: a palette
                            // no longer remakes it.
                            mask.slots.clear();
                        }
                    },
                )
            })
            .collect::<Vec<_>>();
        let shape = mask.shape;
        // Pixel math takes the place of the shape, so neither is chosen.
        let written = mask.expression.is_some();
        let reach = mask.reach;
        let touch_ups = mask.touch_ups.len();
        // A mask of saturated stars is measured by each run, not computed
        // from inputs.
        let measured = mask
            .saturated_stars
            .as_ref()
            .map(|of| (of.stars.len(), self.document.input_label(&of.input)));
        let placed = mask.is_placed();
        let numbered =
            |at: usize, heading: &str| format!("{} · {heading}", if placed { at - 1 } else { at });
        let smoothing = mask.smoothing;
        let grow = mask.grow;
        // The range of color the mask selects, with its controls.
        let color = mask.color_range().cloned();
        let starting_color = self.document.starting_color_range();
        let mut by_color: Vec<AnyElement> = Vec::new();
        if let Some(range) = &color {
            let hues = ColorRange::HUES
                .iter()
                .enumerate()
                .map(|(index, (name, hue))| {
                    let hue = *hue;
                    Self::act(
                        *name,
                        ("mask-hue", index),
                        range.width < 360.0 && range.hue == hue,
                        cx,
                        move |this| this.change_mask_color(|range| range.hue = hue),
                    )
                })
                .collect::<Vec<_>>();
            by_color.push(Self::field("Hue", wrap().children(hues)).into_any_element());
            by_color.push(
                self.labelled_slider(
                    format!(
                        "Hue {:.0}° ({})",
                        range.hue,
                        ColorRange::hue_name(range.hue).to_lowercase()
                    ),
                    SliderId::ColorHue,
                    range.hue / 360.0,
                    cx,
                )
                .into_any_element(),
            );
            by_color.push(
                self.labelled_slider(
                    if range.width >= 360.0 {
                        "Every hue: width 360°".to_string()
                    } else {
                        format!("Width {:.0}°", range.width)
                    },
                    SliderId::ColorWidth,
                    (range.width - 1.0) / 359.0,
                    cx,
                )
                .into_any_element(),
            );
            by_color.push(
                self.labelled_slider(
                    format!("Saturation from {:.2}", range.saturation[0]),
                    SliderId::ColorSaturationLow,
                    range.saturation[0],
                    cx,
                )
                .into_any_element(),
            );
            by_color.push(
                self.labelled_slider(
                    format!("Saturation to {:.2}", range.saturation[1]),
                    SliderId::ColorSaturationHigh,
                    range.saturation[1],
                    cx,
                )
                .into_any_element(),
            );
            by_color.push(
                self.labelled_slider(
                    format!("Brightness from {:.2}", range.brightness[0]),
                    SliderId::ColorBrightnessLow,
                    range.brightness[0],
                    cx,
                )
                .into_any_element(),
            );
            by_color.push(
                self.labelled_slider(
                    format!("Brightness to {:.2}", range.brightness[1]),
                    SliderId::ColorBrightnessHigh,
                    range.brightness[1],
                    cx,
                )
                .into_any_element(),
            );
            by_color.push(
                self.labelled_slider(
                    format!("Soft edge {:.0}%", range.softness * 100.0),
                    SliderId::ColorSoftness,
                    range.softness,
                    cx,
                )
                .into_any_element(),
            );
            // The input read as each primary of the color.
            for (place, label) in ["Red from", "Green from", "Blue from"]
                .into_iter()
                .enumerate()
            {
                let choices = self
                    .document
                    .channels()
                    .into_iter()
                    .enumerate()
                    .map(|(index, channel)| {
                        Self::act(
                            self.document.input_label(&channel),
                            ("mask-color-input", place * 64 + index),
                            range.inputs[place] == channel,
                            cx,
                            move |this| {
                                let channel = channel.clone();
                                this.change_mask_color(|range| range.inputs[place] = channel);
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                by_color.push(Self::field(label, wrap().children(choices)).into_any_element());
            }
        }
        let objects = mask.objects.clone();
        let object_block = objects
            .map(|of| self.object_mask_block(id, &of, cx))
            .unwrap_or_default();
        let removes = self.brush_removes;
        let set_shape = move |this: &mut Self, shape| {
            if let Some(mask) = this.document.mask_mut(id) {
                mask.shape = shape;
                mask.expression = None;
            }
        };
        Panel::new()
            .child(Self::title(
                format!("Mask: {}", mask.name),
                if placed {
                    "A mask of what is on the picture. Any layer can use this mask or its inverse."
                } else {
                    "A mask computed from inputs at each pixel. Any layer can use this mask or its inverse."
                },
            ))
            .group()
            .child(Self::field("View", Self::choice_row()
                    .child(Self::act(
                        "Mask",
                        "mask-view-mask",
                        !self.mask_shows_picture,
                        cx,
                        |this| this.mask_shows_picture = false,
                    ))
                    .child(Self::act(
                        "Picture",
                        "mask-view-picture",
                        self.mask_shows_picture,
                        cx,
                        |this| this.mask_shows_picture = true,
                    ))))
            .children(Self::help(
                "The Selected row and final picture layout shows the mask and the final picture side by side.",
            ))
            .when_some(measured.clone(), |pane, (count, label)| {
                pane.named("1 · Measured")
                    .child(Self::field(
                        "Stars",
                        div().text_xs().child(super::panes::counted(count, "star")),
                    ))
                    .children(Self::help(format!(
                        "Each run measures the stars that saturated in the {label} stack and covers each with a disc. Continuum subtraction leaves out the stars under this mask when it fits how much of each stack lies under a line. Paint with Adds to leave out more stars, or with Removes to keep a star in the fit; the next run keeps your strokes."
                    )))
            })
            .when(placed && measured.is_none(), |pane| pane.named("1 · Catalog objects"))
            .children(object_block)
            // 1. What the mask is computed from.
            .when(!placed, |pane| pane
            .named("1 · Computed from")
            .child(Self::field("Pixel math", self.mask_math_field(id, cx)))
            .child(Self::field("Inputs", Self::choice_flow().children(inputs)))
            .child(Self::field(
                "Shape",
                Self::choice_row()
                    .child(Self::act(
                        "Lift faint",
                        "mask-lift",
                        !written && shape == MaskShape::PowerOfInverse,
                        cx,
                        move |this| set_shape(this, MaskShape::PowerOfInverse),
                    ))
                    .child(Self::act(
                        "As stretched",
                        "mask-plain",
                        !written && shape == MaskShape::Value,
                        cx,
                        move |this| set_shape(this, MaskShape::Value),
                    )),
            ))
            .children(Self::help(
                "Pixel math is the full definition of the mask. Inputs and Shape are a shortcut: if you choose inputs or a shape, PSF Studio replaces the pixel math with the product of those inputs, lifted for faint signal or as stretched. You can choose up to eight inputs; a ninth replaces the input you chose first. The mask reads each input after its own Stretch step, so the mask follows the inputs.",
            ))
            .when_some(starting_color, |pane, starting| {
                let on = color.is_some();
                pane.child(Self::field(
                    "By color",
                    Self::act("Select a color", "mask-by-color", on, cx, move |this| {
                        let result = if on {
                            // Back to the product of the mask's inputs.
                            if let Some(mask) = this.document.mask_mut(id) {
                                // A name a person gave the mask stays.
                                if mask
                                    .by_color
                                    .as_ref()
                                    .is_some_and(|range| range.name() == mask.name)
                                {
                                    mask.name = SharedMask::name_for(&mask.inputs);
                                }
                                mask.expression = None;
                                mask.by_color = None;
                            }
                            Ok(())
                        } else {
                            this.document.set_mask_color(id, starting.clone())
                        };
                        if let Err(problem) = result {
                            this.say(&problem);
                        }
                    }),
                ))
                .children(by_color)
                .children(Self::help(
                    "Select a color makes the mask white where the picture has one color, and replaces the pixel math above. Choose the color with Hue, and how much of the color wheel around it to include with Width; at 360° the mask includes every hue. Saturation from and to choose how strong the color must be: 0 is gray, 1 is a pure color. Brightness from and to choose how bright a pixel must be. Dark sky has no real color, only noise, so keep Brightness from above the sky: raise it until the sky is black in the mask. Soft edge fades the mask out past all of these limits; at 0% the edges are hard. The color at each pixel is made of three inputs, each after its own Stretch step. It is the color of those inputs, not of the finished picture, so later color steps do not move the mask.",
                ))
            })
            // 2. How the computed mask is adjusted.
            .named("2 · Adjust")
            .child(self.labelled_slider(
                format!("Reach {reach:.2}"),
                SliderId::Reach,
                (reach.log2() + 2.0) / 4.0,
                cx,
            ))
            .child(self.labelled_slider(
                if grow < 0.0 {
                    format!("Shrink by {:.1} px", -grow)
                } else {
                    format!("Grow by {grow:.1} px")
                },
                SliderId::MaskGrow,
                grow / (2.0 * SharedMask::MOST_GROW) + 0.5,
                cx,
            ))
            .child(self.labelled_slider(
                format!("Smoothing {smoothing:.1} px"),
                SliderId::Smoothing,
                smoothing / 32.0,
                cx,
            ))
            .children(Self::help(
                "Reach below 1 extends the mask into faint signal; above 1 limits it to strong signal. Grow widens the white parts of the mask by a number of pixels, so a mask of stars also covers their halos. Drag left of the middle to shrink the mask instead, which keeps it away from the edges of what it covers. Smoothing then blurs the mask so that noise in the inputs does not show as speckle in the layers behind it; at 0 the mask is not blurred. Grow first, then smooth, for a star mask with soft edges.",
            )))
            // 3. Strokes painted over the computed mask.
            .named(numbered(3, "Touch up by hand"))
            .child(Self::field(
                "Painted",
                div().text_xs().child(if touch_ups == 0 {
                    "No strokes yet".to_string()
                } else {
                    super::panes::counted(touch_ups, "stroke")
                }),
            ))
            .child(Self::field(
                "Brush",
                Self::choice_row()
                    .child(Self::act("Adds", "brush-adds", !removes, cx, |this| {
                        this.brush_removes = false
                    }))
                    .child(Self::act("Removes", "brush-removes", removes, cx, |this| {
                        this.brush_removes = true
                    })),
            ))
            .when(touch_ups > 0, |pane| {
                pane.child(Self::field(
                    "",
                    Self::actions().child(Self::act("Clear touch-ups", "mask-clear", false, cx, move |this| {
                        if let Some(mask) = this.document.mask_mut(id) {
                            mask.touch_ups.clear();
                        }
                    })),
                ))
            })
            .children(Self::help(
                "Choose the mask brush in the tool strip and paint on the picture. Adds sets the mask to white under a stroke, so layers behind the mask show there. Removes sets it to black. The strokes apply after Reach, Grow and Smoothing.",
            ))
            // 4. Which layers the mask limits.
            .named(numbered(4, "Used by"))
            .child(div().text_xs().child(if users.is_empty() {
                "No layer yet. Select a layer and choose this mask under Mask, Computed from inputs.".to_string()
            } else {
                users.join(", ")
            }))
            .child(Self::actions().child(self.remove_act(id, "Remove mask", "mask-remove", &users, cx, move |this| {
                this.document.remove_mask(id);
                this.selected = Row::Final;
            })))
            .children(self.remove_warning(
                id,
                &users,
                format!(
                    "{} this mask: {}. If you remove the mask, {} everywhere.",
                    if users.len() == 1 { "One layer uses" } else { "These layers use" },
                    users.join(", "),
                    if users.len() == 1 { "that layer shows" } else { "those layers show" },
                ),
                cx,
                move |this| {
                    this.document.remove_mask(id);
                    this.selected = Row::Final;
                },
            ))
            .children(Self::help(
                "Remove mask deletes this mask. If layers use it, PSF Studio lists them and asks you to confirm, because those layers then show everywhere.",
            ))
            .into_any_element()
    }

    /// A layer's mask, and the button that removes it.
    /// A mask by brightness: its sliders when the layer or step has one, or
    /// the button that adds one when it has no mask.
    pub(super) fn range_block(
        &self,
        mask: &Option<MaskRecord>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        match mask {
            Some(MaskRecord::Range { low, high, feather }) => {
                // From and To run to the picture's peak, above white in
                // an HDR picture.
                let peak = self.document.peak();
                let to = if *high >= super::panes::RANGE_BRIGHTEST {
                    format!("{} the brightest", range_label("high"))
                } else {
                    format!("{} {high:.2}", range_label("high"))
                };
                column()
                    .child(
                        self.labelled_slider(
                            format!("{} {low:.2}", range_label("low")),
                            SliderId::RangeLow,
                            *low / peak,
                            cx,
                        )
                            .children(self.pick_in_row(SliderId::RangeLow, 100, cx)),
                    )
                    .child(
                        self.labelled_slider(to, SliderId::RangeHigh, high.min(peak) / peak, cx)
                            .children(self.pick_in_row(SliderId::RangeHigh, 101, cx)),
                    )
                    .child(self.labelled_slider(
                        format!("{} {feather:.2}", range_label("feather")),
                        SliderId::RangeFeather,
                        feather / super::panes::RANGE_MAX_FEATHER,
                        cx,
                    ))
                    .children(Self::help(
                        "Applies only where the brightness is between From and To, fading out over Softness beyond them. A layer that shows an input reads its own brightness; an adjustment or a step reads the picture it changes.",
                    ))
                    .when(peak > 1.0, |pane| {
                        pane.children(Self::help(
                            "This picture is HDR: 1.00 is SDR white, and From and To go up to the brightest value the headroom allows. Set From to 1.00 to select only what is brighter than white.",
                        ))
                    })
            }
            None => column().child(Self::actions().child(Self::act(
                "Mask by brightness",
                "range-add",
                false,
                cx,
                |this| {
                    if let Some(mask) = this.range_mask_mut() {
                        *mask = Some(MaskRecord::Range {
                            low: 0.5,
                            high: super::panes::RANGE_BRIGHTEST,
                            feather: 0.1,
                        });
                    }
                },
            ))),
            Some(_) => column(),
        }
    }

    fn mask_block(&self, layer: &LayerRecord, _: &mut Context<Self>) -> gpui::Div {
        column()
            .child(
                div()
                    .text_xs()
                    .child(mask_words(&self.document, &layer.mask).unwrap_or_else(|| {
                        "None: this layer applies everywhere.".to_string()
                    })),
            )
            .children(Self::help(
                "A mask limits where this layer applies. There are three kinds. Painted: choose the mask brush in the tool strip and paint on the picture. Computed from inputs: a pixel math mask that several layers can share. By brightness: the layer applies only within a range of brightness.",
            ))
    }

    /// Every input's tools in one table: what runs on each, in order, and
    /// whether a run is due. Clicking an input selects it.
    /// An input's processing tools, in the order they run: "BlurXTerminator
    /// · StarXTerminator", or "no tools".
    pub(super) fn tool_words(&self, channel: &str) -> String {
        let tools: Vec<String> = crate::studio_model::input_steps(&self.document, channel)
            .into_iter()
            .filter_map(|listed| {
                let (stage, step) = self.document.step(listed.id)?;
                (stage == StageKind::Linear
                    && step.enabled
                    && crate::studio_model::is_tool_step(step))
                .then(|| step.kind.name().to_string())
            })
            .collect();
        if tools.is_empty() {
            "no tools".to_string()
        } else {
            tools.join(" · ")
        }
    }

    /// For a group of layers that shows a whole group of stacks: whether
    /// each input is stretched before they are combined, or the group is
    /// stretched after, while the inputs are still linear. `None` for any
    /// other group.
    fn stretch_place_block(
        &self,
        layer: &LayerRecord,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let after = self.document.stretches_after_combining(layer.id)?;
        let id = layer.id;
        let help = if after {
            "The inputs are combined while still linear, and this group is stretched as one image: select its Output stretch step to set it. Each input's Stretch step is off, with its settings kept. A Linear fit of the inputs, under Step in the Inputs section, brings them to one level first."
        } else {
            "Each input is stretched by its own Stretch step, then the stretched inputs are combined. After combining keeps the inputs linear, combines them, and stretches this group as one image."
        };
        Some(
            column()
                .child(Self::field(
                    "Stretch",
                    Self::choice_row()
                        .child(Self::act(
                            "Each input",
                            "stretch-each",
                            !after,
                            cx,
                            move |this| {
                                this.document.set_stretch_after_combining(id, false);
                            },
                        ))
                        .child(Self::act(
                            "After combining",
                            "stretch-after",
                            after,
                            cx,
                            move |this| {
                                this.document.set_stretch_after_combining(id, true);
                            },
                        )),
                ))
                .children(Self::help(help)),
        )
    }

    /// For a layer or group with an Output stretch of its own: whether it
    /// shows its input before or after the input's stretch, and Match at
    /// the edge for one that shows it before, behind a mask. `None` for a
    /// layer the choice is not offered to.
    fn second_stretch_block(
        &self,
        layer: &LayerRecord,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let id = layer.id;
        let before = layer.before_stretch;
        if !before && !self.document.offers_before_stretch(id) {
            return None;
        }
        let is_group = layer.source == LayerSource::Group;
        let help = match (before, is_group) {
            (true, false) => "This layer shows its input before the input's Stretch steps, so its own Output stretch is the only stretch it has. Use it to stretch one input a second way: a gentler stretch for a bright core, shown through a mask over the layer that has the first stretch. The input's steps after its stretch do not change this layer.",
            (true, true) => "The layers of this group show their inputs before the inputs' Stretch steps, so the group's own Output stretch is the only stretch they have. Use it to stretch the same inputs a second way, shown through a mask. The inputs' steps after their stretch do not change this group.",
            (false, false) => "This layer shows its input after the input's Stretch steps, and its own Output stretch then stretches it again. Before stretch makes this layer's own stretch the only one, so the same input can have a second stretch here.",
            (false, true) => "The layers of this group show their inputs after the inputs' Stretch steps, and the group's own Output stretch then stretches them again. Before stretch makes the group's own stretch the only one.",
        };
        let second = self.document.second_stretch(id);
        let matching = self.edge_matching();
        let can_match = second
            .as_ref()
            .is_some_and(|second| second.background.is_some() && second.masked);
        Some(
            column()
                .child(Self::field(
                    "Input shown",
                    Self::choice_row()
                        .child(Self::act(
                            "After stretch",
                            "input-after-stretch",
                            !before,
                            cx,
                            move |this| {
                                this.document.set_before_stretch(id, false);
                            },
                        ))
                        .child(Self::act(
                            "Before stretch",
                            "input-before-stretch",
                            before,
                            cx,
                            move |this| {
                                this.document.set_before_stretch(id, true);
                            },
                        )),
                ))
                .children(Self::help(help))
                .when(can_match, |block| {
                    block
                        .child(if matching == Some(id) {
                            Self::actions().child(Self::act("Stop matching", "edge-match-stop", true, cx, |this| {
                                this.stop_edge_match()
                            }))
                        } else {
                            Self::actions().child(Self::act(
                                "Match at the edge",
                                "edge-match",
                                false,
                                cx,
                                move |this| {
                                    if let Err(reason) = this.start_edge_match(id) {
                                        this.edge_match_line = reason;
                                    }
                                },
                            ))
                        })
                        .children(Self::help(
                            "Sets the Background of this layer's Masked stretch so that the layer is as bright as the picture beneath it where the mask fades out. The join then does not show as a ring. Measuring a large picture takes several seconds. Match again after you change the mask or the first stretch.",
                        ))
                })
                .when(
                    can_match && !self.edge_match_line.is_empty(),
                    |block| block.child(Self::note(self.edge_match_line.clone())),
                )
                .when(before && second.is_some() && !can_match, |block| {
                    block.children(Self::help(
                        "Match at the edge is offered when this layer has a mask and its Output stretch is a Masked stretch.",
                    ))
                }),
        )
    }

    /// The histogram, always at the top of the inspector: of what the
    /// selected row's pane shows, named in its title. It folds. `None` for
    /// a row with no histogram, such as a mask.
    fn histogram_section(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let place = self.histogram_place()?;
        let masked = self
            .histogram
            .as_ref()
            .is_some_and(|histogram| histogram.masked);
        let title = format!(
            "Histogram · {}{}",
            place.name(&self.document),
            if masked { " · masked area" } else { "" }
        );
        Some(self.section("histogram", title, true, cx, |this, cx| {
            this.histogram_block(cx)
        }))
    }

    /// The histogram's chart and counts: red, green and blue over the
    /// luminance, with the share of pixels clipped to black and to white.
    ///
    /// A click on the chart changes its scale between linear and
    /// logarithmic, and the pointer over it shows the larger chart beside
    /// the inspector.
    fn histogram_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        // While the picture is read again, the chart is of the picture
        // before the last change, and a note says how far the reading is,
        // or why it stopped.
        let Some(histogram) = self.histogram.clone() else {
            return column().child(Self::note(
                self.histogram_note(false)
                    .unwrap_or_else(|| "Reading the picture…".to_string()),
            ));
        };
        // A reading under way changes several times a second, so it is one
        // short line in the place of the scale's line: the controls beneath
        // the chart stay where they are. Its progress is in the activity
        // list. A reading that stopped keeps its full note.
        let updating = self.histogram_failure().is_none() && self.histogram_wait().is_some();
        let stale = if updating {
            None
        } else {
            self.histogram_note(true)
        };
        let (black, white) = (histogram.black * 100.0, histogram.white * 100.0);
        let above = histogram.above * 100.0;
        // Of a color picture alone: a gray one has no color to lose.
        let bright = (!histogram.gray).then_some(histogram.bright * 100.0);
        let empty = histogram.masked && histogram.pixels == 0;
        let log = self.histogram_log;
        let chart = gpui::canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let peak = histogram.peak() as f32;
                let bar = |count: f32| crate::histogram::bar_height(count, peak, log);
                let width = f32::from(bounds.size.width) / crate::histogram::BINS as f32;
                let height = f32::from(bounds.size.height);
                // SDR white, where an HDR picture's range goes above it.
                if let Some(white) = histogram.white_at() {
                    window.paint_quad(gpui::fill(
                        gpui::Bounds::new(
                            gpui::point(
                                bounds.origin.x + gpui::px(f32::from(bounds.size.width) * white),
                                bounds.origin.y,
                            ),
                            gpui::size(gpui::px(1.0), bounds.size.height),
                        ),
                        gpui::rgb(super::panes::QUIET),
                    ));
                }
                // Luminance first, in gray, then each channel over it; a
                // gray picture has the luminance alone.
                for (channel, color) in histogram.drawn().iter().copied() {
                    for (index, count) in histogram.bins[channel].iter().enumerate() {
                        let tall = bar(*count as f32) * height;
                        if tall <= 0.0 {
                            continue;
                        }
                        let origin = gpui::point(
                            bounds.origin.x + gpui::px(index as f32 * width),
                            bounds.origin.y + gpui::px(height - tall),
                        );
                        window.paint_quad(gpui::fill(
                            gpui::Bounds::new(origin, gpui::size(gpui::px(width), gpui::px(tall))),
                            gpui::rgba(color),
                        ));
                    }
                }
            },
        )
        .w_full()
        .h(gpui::px(80.0));
        column()
            .when(empty, |block| {
                block.child(Self::note(
                    "The mask covers none of the sampled picture. Paint it larger, or move it, to see its area here.",
                ))
            })
            .child(
                div()
                    .id("histogram-chart")
                    .bg(gpui::rgb(0x111316))
                    .cursor_pointer()
                    .role(gpui::Role::Button)
                    .aria_label(if log {
                        "Histogram, logarithmic scale. Click for linear."
                    } else {
                        "Histogram, linear scale. Click for logarithmic."
                    })
                    .child(chart)
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        this.histogram_hovered = *over;
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.histogram_log = !this.histogram_log;
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .children(stale.map(Self::note))
            .child(Self::note(if updating {
                "Updating…".to_string()
            } else {
                format!(
                    "{} scale · click the chart to change",
                    if log { "Log" } else { "Linear" }
                )
            }))
            .child(Self::reading(
                "Clipped",
                format!("{black:.2}% black, {white:.2}% white"),
            ))
            .when(above > 0.0, |block| {
                block.child(Self::reading("Above white", format!("{above:.2}%")))
            })
            .children(
                bright.map(|bright| Self::reading("Bright", format!("{bright:.2}% above 0.8"))),
            )
            .children(
                self.picture_sky
                    .map(|sky| Self::reading("Sky", super::signal_noise::sky_words(sky))),
            )
            .children(self.picture_sky.and_then(|_| {
                Self::help(
                    "Sky is the red, green and blue of the darkest part of the picture. When the three are about equal, the sky is gray and the colors above it are balanced. In a picture that nebulosity fills there is no empty sky, so its faintest part is measured instead and may rightly have a color.",
                )
            }))
            .children(Self::help(
                "A logarithmic scale draws each bar by the logarithm of its count, so the few bright pixels of a mostly dark picture show beside the sky. Hold the pointer over the chart for a larger one. Bright is the share of pixels with a channel above 0.8: there a pixel has little room left for color. Stars are always among them. When a large area is, stretch the colored parts less.",
            ))
    }

    /// HDR: whether the whole picture may be brighter than SDR white, and how
    /// far.
    fn hdr_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let headroom = self.document.headroom;
        let mut block = column().child(Self::field(
            "HDR",
            Self::act(
                if headroom.is_some() { "On" } else { "Off" },
                "picture-hdr",
                headroom.is_some(),
                cx,
                move |this| this.set_hdr(headroom.is_none()),
            ),
        ));
        if let Some(headroom) = headroom {
            let (_, label, low, high) = crate::tone_step::HEADROOM;
            block = block
                .child(self.labelled_slider(
                    format!("{label} {headroom:.1} stops"),
                    SliderId::Headroom,
                    (headroom - low) / (high - low),
                    cx,
                ))
                .child(self.knee_slider(cx));
        }
        if let Some(warning) = self.hdr_warning() {
            block = block.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(super::panes::WARNING))
                    .text_xs()
                    .child(warning),
            );
        }
        block = block.child(self.above_white_block(cx));
        block.children(Self::help(
            "With HDR on, the whole picture may be brighter than SDR white, up to the headroom (each stop doubles the light): the stretches, the combined picture and every Finish step. Every stretch continues above its knee into the headroom, so the band's brightest sample reaches the top; Layered, HDR also compresses the core. A lower knee gives the bright core more of the headroom and more contrast there. Every view of the picture shows it brighter than white on an HDR display. Export it as AVIF, a 32-bit float TIFF, FITS or XISF to keep it.",
        ))
    }

    /// Above white: whether the finished picture clips values above its
    /// peak or rolls them off, and the roll-off's knee.
    fn above_white_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let roll_off = self.document.roll_off;
        let mut block = column().child(Self::field(
            "Above white",
            Self::act(
                if roll_off.is_some() {
                    "Roll off"
                } else {
                    "Clip"
                },
                "picture-above-white",
                roll_off.is_some(),
                cx,
                move |this| {
                    this.document.set_roll_off(
                        roll_off
                            .is_none()
                            .then_some(crate::tone_step::DEFAULT_ROLL_OFF_KNEE),
                    );
                },
            ),
        ));
        if let Some(knee) = roll_off {
            let (_, label, low, high) = crate::tone_step::ROLL_OFF_KNEE;
            block = block.child(self.value_slider(
                label.to_string(),
                f64::from(knee),
                low,
                high,
                false,
                SliderId::RollOffKnee,
                303,
                cx,
            ));
        }
        block.children(Self::help(
            "Layers that add, an Exposure and other steps can leave parts of the finished picture brighter than white. Clip stops each channel at white, so a star core that goes past white turns pure white. Roll off compresses brightness above the Knee so that it approaches white without reaching it, and scales a pixel's three channels alike, so the core keeps its color. Roll off also darkens what is between the Knee and white a little; a higher Knee changes less of the picture. In an HDR picture, white here is the top of the headroom.",
        ))
    }

    /// The picture's HDR knee, as a slider.
    fn knee_slider(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (_, label, low, high) = crate::tone_step::HDR_KNEE;
        let knee = self
            .document
            .hdr_knee
            .unwrap_or(crate::tone_step::DEFAULT_HDR_KNEE);
        self.value_slider(
            label.to_string(),
            (knee) as f64,
            low,
            high,
            false,
            SliderId::HdrKnee,
            302,
            cx,
        )
    }

    /// Export: the final picture at full resolution, to a file.
    fn export_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        self.export_block_of(crate::studio_model::Place::Final, cx)
    }

    /// Export for a row other than the final picture: what its pane shows,
    /// as a file. Folded until asked for, under the row's controls.
    fn export_row_section(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let place = self.selected_place();
        if place == crate::studio_model::Place::Final || self.store_path().is_none() {
            return None;
        }
        let name = place.name(&self.document);
        Some(self.section(
            "export-row",
            format!("Export · {name}"),
            false,
            cx,
            move |this, cx| {
                this.export_block_of(place.clone(), cx).children(Self::help(
                    "Saves what this row's pane shows as a file, at full resolution. What the document does not stretch at this row is written as its samples are, so an input before its Stretch step is linear. One input, or a mask, is written with one channel in FITS, XISF and TIFF.",
                ))
                .child(this.editor_block(place.clone(), cx))
            },
        ))
    }

    /// The sizes an export is written at: the picture's own, or a smaller
    /// copy's long side in pixels.
    fn export_sizes(&self, cx: &mut Context<Self>) -> gpui::Div {
        let sizes = [None, Some(4096), Some(2560), Some(1600)];
        Self::choices(
            2,
            sizes.into_iter().enumerate().map(|(index, side)| {
                let label = match side {
                    Some(side) => format!("{side} px"),
                    None => "Full".to_string(),
                };
                Self::act(
                    label,
                    ("export-size", index),
                    self.export_side == side,
                    cx,
                    move |this| this.export_side = side,
                )
            }),
        )
    }

    /// The Export controls for the picture at `place`.
    fn export_block_of(
        &self,
        place: crate::studio_model::Place,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let running = self.export.clone();
        let of_final = place == crate::studio_model::Place::Final;
        column()
            .child(Self::field(
                "Format",
                Self::choices(
                    3,
                    super::export::EXPORT_FORMATS
                        .iter()
                        .enumerate()
                        .map(|(index, (extension, label))| {
                            let extension: &'static str = extension;
                            Self::act(
                                *label,
                                ("export-format", index),
                                self.export_format() == extension,
                                cx,
                                move |this| this.export_format = Some(extension),
                            )
                        }),
                ),
            ))
            .child(Self::field("Size", self.export_sizes(cx)))
            .children(self.export_side.is_some().then(|| {
                Self::help(
                    "Writes a smaller copy, such as one to post on the web. PSF Studio makes the picture smaller so its long side is this many pixels, and sharpens it a little.",
                )
            }).flatten())
            .when(self.export_format() == "tif", |block| {
                block.child(Self::field(
                    "TIFF",
                    Self::choices(
                        2,
                        [
                            Self::act("16-bit", "tiff-16", !self.tiff_float, cx, |this| {
                                this.tiff_float = false
                            }),
                            Self::act("32-bit float", "tiff-32", self.tiff_float, cx, |this| {
                                this.tiff_float = true
                            }),
                        ],
                    ),
                ))
            })
            .child({
                use seiza_compose::space::OutputSpace;
                let chosen = self.document.output_space();
                Self::field(
                    "Color space",
                    Self::choices(
                        2,
                        [
                            OutputSpace::DisplayP3,
                            OutputSpace::Srgb,
                            OutputSpace::AdobeRgb,
                            OutputSpace::Rec2020,
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, space)| {
                            Self::act(
                                psf_studio_core::color::space_name(space),
                                ("export-space", index),
                                space == chosen,
                                cx,
                                move |this| this.document.set_output_space(space),
                            )
                        }),
                    ),
                )
            })
            // Rec. 2020 holds every color of the picture, so there is
            // nothing to bring inside it.
            .when(
                self.document.output_space() != seiza_compose::space::OutputSpace::Rec2020,
                |block| {
                    block.child(Self::field(
                        "Intent",
                        self.output_intent_choices("export-intent", cx),
                    ))
                },
            )
            .when(
                self.export_format() == "jpg" && self.document.headroom.is_some(),
                |block| {
                    let sdr_only = self.jpeg_sdr_only;
                    block.child(Self::field(
                        "JPEG",
                        Self::choices(
                            2,
                            [
                                Self::act("Gain map", "jpeg-gain-map", !sdr_only, cx, |this| {
                                    this.jpeg_sdr_only = false
                                }),
                                Self::act("SDR only", "jpeg-sdr", sdr_only, cx, |this| {
                                    this.jpeg_sdr_only = true
                                }),
                            ],
                        ),
                    ))
                },
            )
            .when(self.server_save.linked() && of_final, |block| {
                block.child(Self::field(
                    "Project",
                    Self::act(
                        "Also save to the project",
                        "export-to-project",
                        self.server_save.export_to_project,
                        cx,
                        |this| {
                            this.server_save.export_to_project = !this.server_save.export_to_project
                        },
                    ),
                ))
            })
            .child(Self::actions().child(match running {
                Some(run) => Self::act("Stop export", "export-stop", false, cx, move |_| run.stop()),
                None => Self::button("Export…", "export", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.open_menu = None;
                        this.pick_export_of(place.clone(), cx);
                        cx.stop_propagation();
                        cx.notify();
                    },
                )),
            }))
            .when(!self.export_line.is_empty(), |block| {
                block.child(Self::note(self.export_line.clone()))
            })
            .children(Self::help(
                "Saves the picture as the canvas shows it, cropped, at full resolution: TIFF at 16 bits per channel or as 32-bit floats, PNG at 16 bits, JPEG at 8 bits, FITS or XISF as 32-bit floats, or AVIF as HDR (PQ, Rec. 2020), which keeps an HDR picture's brightest areas above SDR white. A JPEG of an HDR picture contains an SDR rendition, which any program shows, and with a gain map an HDR display shows the brightest areas above SDR white too; SDR only omits the gain map. The SDR rendition matches the picture up to four-fifths of SDR white, with brighter areas compressed below white. Format sets the file's extension; an HDR picture starts as AVIF. A 32-bit float TIFF also keeps values above SDR white as they are. An extension typed in the name takes precedence. Every format is written in the picture's Color space: Display P3, for most wide-gamut screens; sRGB, for apps and sites that ignore profiles; Adobe RGB, for print; or Rec. 2020, the full range, which few screens show. Colors outside the space lose saturation while keeping their brightness and hue. Intent chooses how: Relative keeps every color inside the space exact and moves out-of-gamut colors to the edge, so some distinct colors can merge; Perceptual also reduces saturation near the edge so differences between saturated colors stay visible. Proof in the top bar shows the result on the canvas. A TIFF, PNG, or JPEG embeds the space's color profile, and a FITS or XISF records the space in its COLORSPC keyword. An AVIF is tagged Rec. 2020, as HDR readers expect, and contains only the colors of the Color space. The picture keeps both choices, and PSF Guard's server uses them too. An HDR JPEG in Adobe RGB is saved as its SDR rendition alone. For a picture on a PSF Guard server, Also save to the project uploads the file to the project as well, with the document revision it came from.",
            ))
    }

    fn inspect_final(&self, cx: &mut Context<Self>) -> AnyElement {
        Panel::new()
            .child(Self::title("Final picture", "Every step of the document."))
            .group()
            .child(self.hdr_block(cx))
            .child(self.crop_block(cx))
            .named("Export")
            .child(self.export_block(cx))
            .group()
            .child(self.editor_block(crate::studio_model::Place::Final, cx))
            .group()
            .child(self.workspace_block(cx))
            .into_any_element()
    }

    /// What the picture keeps: the automatic crop, the trimmed crop, the
    /// whole image, or the frame committed with the Crop tool.
    fn crop_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let crop = self.document.crop;
        // A picture turned by quarter turns with nothing cut from it has
        // the automatic crop, which the record keeps as a rectangle.
        let automatic = crop == self.automatic_crop_as_turned();
        let drawn = matches!(crop, CropRecord::Region { .. }) && !automatic;
        let size = match crop {
            CropRecord::Region { width, height, .. } => Some((width, height)),
            CropRecord::Trimmed => self
                .band_info
                .trimmed_crop
                .map(|[_, _, width, height]| (width, height)),
            _ => self
                .band_info
                .automatic_crop
                .filter(|_| crop == CropRecord::Automatic)
                .map(|[_, _, width, height]| (width, height)),
        };
        column()
            .child(Self::field(
                "Crop",
                column()
                    .child(Self::choices(
                        2,
                        [
                            Self::act("Auto", "crop-auto", automatic, cx, |this| {
                                this.document.crop = this.automatic_crop_as_turned();
                                this.refresh_canvas();
                                this.canvas.edit(|canvas| canvas.fit());
                            }),
                            Self::button("Trimmed", "crop-trimmed", crop == CropRecord::Trimmed)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_menu = None;
                                    this.choose_trimmed_crop(cx);
                                    this.refresh_canvas();
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                            Self::act(
                                "Whole",
                                "crop-whole",
                                crop == CropRecord::Whole,
                                cx,
                                |this| {
                                    this.document.crop = CropRecord::Whole;
                                    this.refresh_canvas();
                                    this.canvas.edit(|canvas| canvas.fit());
                                },
                            ),
                            Self::act("Drawn", "crop-drawn", drawn, cx, |this| {
                                this.tool = Tool::Crop;
                            }),
                        ],
                    ))
                    .children(size.map(|(width, height)| {
                        Self::note(format!("{width} × {height} pixels"))
                    })),
            ))
            .children(Self::help(
                "Auto crops to the largest rectangle every input covers, so the picture has no empty edge, and keeps a turn of 90° or 180°. Trimmed removes only the rows and columns where no pixel has every input, so an edge that is not straight stays, with black where an input is missing. Whole shows every pixel. Trimmed and Whole show the picture upright. Drawn opens the Crop tool: set its frame, which you can rotate, and commit the crop.",
            ))
    }

    // ---- blocks under the row's controls --------------------------------

    /// The zoom and the pyramid level the view reads. Every step's result
    /// is drawn at any zoom: the tools ran on the whole stack when the store
    /// was prepared.
    fn zoom_notes(&self, _channel: &str) -> gpui::Div {
        let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
        let level = level_for_zoom(zoom, self.levels);
        column().child(Self::reading(
            "Zoom",
            format!("{:.0}%, pyramid level {level}", zoom * 100.0),
        ))
    }

    /// The round trip to another editor for the picture at `place`: the
    /// button that writes it to a file, adds a layer that shows the file,
    /// and opens the file in the editor chosen in Settings.
    fn editor_block(&self, place: crate::studio_model::Place, cx: &mut Context<Self>) -> gpui::Div {
        column()
            .child(Self::group_name("External editor"))
            .child(Self::actions().child(Self::act(
                "Open in external editor",
                "editor-open",
                false,
                cx,
                move |this| {
                    if let Err(reason) = this.open_in_editor(place.clone(), true) {
                        this.tell_export(&reason);
                    }
                },
            )))
            .children(Self::help(
                format!(
                    "Writes this picture as a {} beside the document, adds a layer on top of every layer that shows the file, and opens the file in {}. Save it there and the layer shows the edit. The file is the whole frame, without the crop, so the layer lines up with the picture. Hide or remove the layer to go back to Studio's picture. Choose the format and the app under Settings › External editor.",
                    self.canvas_settings.editor_format.label(),
                    self.editor_app_name()
                ),
            ))
    }

    /// A picture as one file: the buttons that write the open picture's
    /// workspace and open one as a new picture.
    fn workspace_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        // While a workspace is written or read, the one button stops it.
        if let Some(task) = self.workspace_task() {
            return column()
                .child(Self::group_name("Workspace"))
                .child(Self::note(task.describe()))
                .child(Self::act("Stop", "workspace-stop", false, cx, |this| {
                    this.stop_workspace()
                }));
        }
        column()
            .child(Self::group_name("Workspace"))
            .child(
                Self::actions().children(
                    [
                        Self::button("Export workspace…", "workspace-export", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.open_menu = None;
                                this.pick_export_workspace(cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                        Self::button("Import workspace…", "workspace-import", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.open_menu = None;
                                this.pick_import_workspace(cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                    ],
                ),
            )
            .children(Self::help(
                "Export workspace writes one .psfstudio file that contains this picture's document, its history, the files its layers show and the channel stacks it was made from, to open on another computer with no PSF Guard server. Import workspace opens such a file as a new picture and prepares it from its stacks, which runs the picture's tools again.",
            ))
    }

    /// A layer that shows an image file: its file, and the controls every
    /// layer has.
    fn inspect_file_layer(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> AnyElement {
        let id = layer.id;
        let Some(file) = layer.source.file() else {
            return div().into_any_element();
        };
        // Whether the file is there is what Studio last saw when it looked
        // at the followed files: drawing does not read the disk.
        let follows = file
            .follows
            .as_ref()
            .filter(|_| self.follows_file(id))
            .map(|path| format!("Follows {}", path.display()));
        Panel::new()
            .child(Self::title(
                layer.name.clone(),
                "A layer that shows an image file.",
            ))
            .group()
            .child(self.shows_block(
                "Only shows this layer's file, without its opacity or blend, and without the layers beneath.",
                cx,
            ))
            .named("File")
            .child(Self::note(file.name.clone()))
            .children(follows.map(Self::note))
            .children(self.file_layer_state(id).map(Self::note))
            .child(Self::actions().child(Self::act(
                "Open in external editor",
                "layer-editor-open",
                false,
                cx,
                move |this| {
                    if let Err(reason) = this.open_layer_in_editor(id, true) {
                        this.say(&reason);
                    }
                },
            )))
            .children(Self::help(
                "The picture keeps its own copy of the file. While the file it was added from is still there, the layer follows it: save the file in another app and the layer shows the new content. Open in external editor opens that file in the app chosen under Settings › External editor. The file's values are read as display values in the picture's working space; a color profile in the file is not read.",
            ))
            .with(self.layer_groups(layer, cx))
            .into_any_element()
    }

    /// The layer of the stars a tool took out of the picture: the controls
    /// every layer has.
    fn inspect_stars_layer(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> AnyElement {
        Panel::new()
            .child(Self::title(
                layer.name.clone(),
                "The stars a Star removal took out, added back over the picture.",
            ))
            .group()
            .child(self.shows_block(
                "Only shows this layer, without its opacity or blend, and without the layers beneath.",
                cx,
            ))
            .with(self.layer_groups(layer, cx))
            .into_any_element()
    }

    /// The groups of controls every layer has: its opacity and blend, its
    /// masks, what can be added to it, and its place among the layers.
    fn layer_groups(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> Panel {
        let id = layer.id;
        Panel::new()
            .named("Blending")
            .child(self.labelled_slider(
                format!("{} {:.0}%", opacity_label(), layer.opacity * 100.0),
                SliderId::Opacity,
                layer.opacity,
                cx,
            ))
            .child(self.blend_block(layer, cx))
            .named("Mask")
            .child(self.mask_block(layer, cx))
            .child(self.shared_mask_block(layer, cx))
            .named("Add")
            .child(Self::field(
                "Adjust",
                self.adjustment_menu("adjust-own", "Add to this", cx, move |this, name| {
                    let step = operation(name, Accepts::Display);
                    let step_id = step.id;
                    if this.document.insert_layer_step(id, step).is_ok() {
                        this.selected = Row::LayerStep {
                            layer: id,
                            step: step_id,
                        };
                    }
                }),
            ))
            .named("Layer")
            .child(Self::row_block(
                Some(self.order_block(id, cx)),
                vec![self.remove_act(
                    id,
                    "Remove",
                    "layer-remove",
                    &self.clipped_to_layer(id),
                    cx,
                    move |this| {
                        this.document.remove_layer(id);
                        this.selected = Row::Final;
                    },
                )],
                LAYER_ORDER_HELP,
            ))
            .children(self.layer_remove_warning(id, cx))
    }

    /// Where a heal stroke goes, for the selected row.
    pub(super) fn heal_target(&self) -> String {
        match &self.selected {
            Row::Input(channel)
            | Row::InputStack(channel)
            | Row::InputStep { channel, .. }
            | Row::InputGroup { first: channel, .. } => {
                format!("the {} input only", self.document.input_label(channel))
            }
            Row::Layer(layer) | Row::LayerStep { layer, .. } | Row::LayerMask(layer) => {
                match self.layer(*layer) {
                    Some(layer) if layer.source.shows_pixels() => {
                        format!("the layer {} only", layer.name)
                    }
                    Some(layer) if layer.source.is_adjustment() => format!(
                        "the picture after {}, as a Heal layer right above it",
                        layer.name
                    ),
                    _ => "nothing: a group has no pixels to heal".to_string(),
                }
            }
            Row::Combined | Row::Final | Row::Mask(_) => "the whole picture".to_string(),
        }
    }

    /// A selected heal's choices: its source, and whether its copy is
    /// matched to the place healed.
    fn heal_step_options(&self, step: &StepRecord, cx: &mut Context<Self>) -> Option<gpui::Div> {
        use super::heal::{offset_words, HealPick};
        let StepKind::Heal {
            offset,
            shift,
            matched,
            ..
        } = &step.kind
        else {
            return None;
        };
        let id = step.id;
        let picking = self.heal_pick == Some(HealPick::Step(id));
        let is_matched = matched.is_some() || shift.iter().any(|value| *value != 0.0);
        // A heal of an input copies the stacked samples, which Studio does
        // not measure.
        let measured = self.heal_beneath(id).is_some();
        let copies = if picking {
            "Click the picture where the start of this heal's stroke should copy from.".to_string()
        } else {
            match offset_words(*offset) {
                Some(words) => {
                    format!("Copies from {words}. The source is marked in red on the picture.")
                }
                None => "Copies from the healed pixels themselves.".to_string(),
            }
        };
        let copies = if measured && !picking {
            format!(
                "{copies} Click Choose again to let Studio choose a new source for this stroke."
            )
        } else {
            copies
        };
        let measuring = self.heal_match_measuring(id);
        let how = if !measured {
            "A heal of an input copies its source as it is."
        } else if measuring {
            "Studio is measuring the match along the stroke. Until the match is measured, the heal copies its source without the new match."
        } else if matched.is_some() {
            "Matched: PSF Studio adjusts the copy to the brightness and color around the stroke, along its whole length."
        } else if is_matched {
            "Matched by one brightness for the whole stroke, as documents saved before this version did. Click Matched to match it along the stroke."
        } else {
            "Exact: the copy is the source as it is."
        };
        Some(
            column()
                .child(Self::field(
                    "Source",
                    Self::actions()
                        .when(measured, |row| {
                            row.child(Self::act(
                                "Choose again",
                                "heal-step-automatic",
                                false,
                                cx,
                                move |this| {
                                    this.heal_pick = None;
                                    this.change_heal(id, Some(None), None);
                                },
                            ))
                        })
                        .child(Self::act(
                            "Pick a point",
                            "heal-step-pick",
                            picking,
                            cx,
                            move |this| this.heal_pick = Some(HealPick::Step(id)),
                        )),
                ))
                .child(Self::note(copies))
                .when(measured, |pane| {
                    pane.child(Self::field(
                        "Copy",
                        Self::choice_row()
                            .child(Self::act(
                                "Matched",
                                "heal-step-matched",
                                matched.is_some() || measuring,
                                cx,
                                move |this| {
                                    this.change_heal(id, None, Some(true));
                                },
                            ))
                            .child(Self::act(
                                "Exact",
                                "heal-step-exact",
                                !is_matched && !measuring,
                                cx,
                                move |this| {
                                    this.change_heal(id, None, Some(false));
                                },
                            )),
                    ))
                })
                .child(Self::note(how.to_string())),
        )
    }

    // ---- the pane -------------------------------------------------------

    pub(super) fn inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = match self.selected.clone() {
            Row::Input(channel) => self.inspect_input(&channel, cx),
            Row::InputGroup { band, first } => self.inspect_input_group(&band, &first, cx),
            Row::InputStack(channel) => self.inspect_input_stack(&channel, cx),
            Row::InputStep { channel, step } => self.inspect_input_step(&channel, step, cx),
            Row::Layer(id) => match self.layer(id) {
                Some(layer) if self.selected_step_layer().is_some() => {
                    self.inspect_step_layer(layer, cx)
                }
                Some(layer) if layer.source.is_adjustment() => {
                    self.inspect_adjustment_layer(layer, cx)
                }
                Some(layer) if layer.source == LayerSource::Group => self.inspect_group(layer, cx),
                Some(layer) if layer.source.file().is_some() => self.inspect_file_layer(layer, cx),
                Some(layer) => self.inspect_band_layer(layer, cx),
                None => Self::note("This layer is gone.").into_any_element(),
            },
            Row::Mask(mask) => self.inspect_mask(mask, cx),
            Row::LayerMask(layer) => self.inspect_layer_mask(layer, cx),
            Row::LayerStep { layer, step } => self.inspect_layer_step(layer, step, cx),
            // The layers combined have no row; a document that selected
            // them shows the final picture's controls.
            Row::Combined => self.inspect_final(cx),
            Row::Final => self.inspect_final(cx),
        };
        let brushing = self.tool == Tool::Brush;
        let gradients_first = self.tool == Tool::Gradient;
        div()
            .id("inspector")
            .flex_none()
            .w(px(self.panel_width))
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .bg(rgb(PANE))
            // The tool in hand's settings are in the bar above the canvas.
            // The row's painted mask is the row's, so it is here: first
            // while the mask brush is in hand, where a person looks while
            // painting, and after the row's other controls otherwise.
            .children(self.histogram_section(cx).map(|block| group().child(block)))
            .when(brushing, |pane| {
                pane.children(
                    self.painted_mask_block(cx)
                        .map(|block| group().child(block)),
                )
            })
            .when(gradients_first, |pane| {
                pane.children(self.gradient_block(cx).map(|block| group().child(block)))
            })
            .child(controls)
            .when(!brushing, |pane| {
                pane.children(
                    self.painted_mask_block(cx)
                        .map(|block| group().child(block)),
                )
            })
            .when(!gradients_first, |pane| {
                pane.children(self.gradient_block(cx).map(|block| group().child(block)))
            })
            .children(
                self.export_row_section(cx)
                    .map(|block| group().child(block)),
            )
            .child(div().flex_1())
            .child(
                group().child(self.section("readout", "Canvas", false, cx, |this, _| {
                    column().children(
                        this.readout()
                            .into_iter()
                            .map(|line| div().text_xs().child(line)),
                    )
                })),
            )
    }
}

/// What a picture's sources folder records about one stack, a line each:
/// its filter, its frames and exposure when they are known, its file, and
/// for a channel split from a one-shot-color stack, that stack and how it
/// was split.
fn stack_fact_lines(facts: &psf_studio_core::prepare::StackFacts) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(filter) = &facts.filter {
        lines.push(format!("Filter: {filter}"));
    }
    if let Some(frames) = facts.frames {
        lines.push(format!("Frames: {frames}"));
    }
    if let Some(seconds) = facts.exposure_seconds {
        lines.push(format!("Exposure: {}", exposure_words(seconds)));
    }
    if let Some(label) = &facts.label {
        lines.push(format!("Name: {label}"));
    }
    if let Some(file) = &facts.file {
        lines.push(format!("File: {}", file.display()));
    }
    if let Some(osc) = &facts.osc {
        lines.push(format!(
            "Split from the one-shot-color stack {}",
            osc.file.display()
        ));
        lines.push(format!("Split mode: {}", osc.split.mode.label()));
    }
    lines
}

/// A total exposure in hours and minutes, or minutes and seconds.
fn exposure_words(seconds: f64) -> String {
    let seconds = seconds.round() as u64;
    let (hours, minutes, rest) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours} h {minutes} min")
    } else if minutes > 0 {
        format!("{minutes} min {rest} s")
    } else {
        format!("{rest} s")
    }
}

/// What a press of the mouse on part of an expression does.
type Press = Box<dyn Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App)>;

/// What a move of the mouse over part of an expression does.
type Drag = Box<dyn Fn(&gpui::MouseMoveEvent, &mut gpui::Window, &mut gpui::App)>;
