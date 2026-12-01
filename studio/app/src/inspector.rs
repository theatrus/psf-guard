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
use super::{SliderId, Studio, Tool};
use crate::image_steps::Accepts;
use crate::studio_model::{
    balance_colors, channel_label, flow_operations, hue_of, input_steps, layer_name,
    level_for_zoom, own_step_for_channel, stack_label, BlendMode, CropRecord, LayerRecord,
    LayerSource, MaskRecord, MaskShape, Row, SharedMask, StageKind, StepKind, StepRecord,
};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, SharedString};
use uuid::Uuid;

/// The steps offered on the combined picture: the core crate's list, which
/// PSF Guard's web page offers too.
pub(super) const FINISH_STEPS: [(&str, Accepts); 11] = crate::studio_model::PICTURE_STEPS;

/// The label of a layer's or a step's opacity, as the core crate has it.
fn opacity_label() -> String {
    crate::studio_model::opacity_control().label
}

/// The label of one number of a mask by brightness, as the core crate has
/// it.
fn range_label(id: &str) -> String {
    crate::studio_model::control_label(&crate::studio_model::range_mask_controls(), id)
}

fn column() -> gpui::Div {
    div().flex().flex_col().gap_1()
}

fn wrap() -> gpui::Div {
    div().flex().flex_wrap().gap_1()
}

/// What moving a layer does, under its Order buttons.
const LAYER_ORDER_HELP: &str = "A layer in a group moves among the group's layers; a group moves with its layers past the next layer or group. A row dragged onto a layer goes above it, or below it when dropped on the layer's lower half; dragged onto a group, it joins the group on top.";
/// What moving a step of an input does, under its Order buttons.
const STEP_ORDER_HELP: &str = "Moves the step past the one above or below it in this input's list. The steps run from the bottom of the list up, and the picture is prepared in that order. You can also drag a step onto another step of the same input.";

/// Where the document keeps a step the inspector shows.
enum StepAt<'a> {
    /// A step of the inputs, as listed under `channel`.
    Input { channel: &'a str, id: Uuid },
    /// The step an adjustment layer holds.
    Holder(&'a LayerRecord),
    /// A layer's own step.
    Own { layer: Uuid, id: Uuid },
    /// A step of the whole picture, in the Finish stage.
    Picture(Uuid),
}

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

    /// The layers list's menu that adds an adjustment layer: exposure,
    /// curves, saturation and green reduction, an output stretch, Tone and
    /// color, a tone curve, a color mixer, a color grading, Multiscale HDR
    /// or HDR to SDR. It goes right above the
    /// selected layer, or on top of every layer when no layer is selected.
    pub(super) fn add_adjustment_picks(cx: &mut Context<Self>) -> Vec<super::widgets::Pick> {
        let mut picks: Vec<_> = ADJUSTMENTS
            .iter()
            .enumerate()
            .map(|(index, (name, _))| {
                let name = *name;
                Self::pick(name, ("add-adjustment", index), false, cx, move |this| {
                    this.add_adjustment_above(this.layer_in_hand(), name)
                })
            })
            .collect();
        // The steps of the whole picture that are not plain adjustments.
        let listed: Vec<&str> = ADJUSTMENTS.iter().map(|(name, _)| *name).collect();
        for (index, (name, accepts)) in FINISH_STEPS.iter().enumerate() {
            let (name, accepts) = (*name, *accepts);
            if listed.contains(&name) {
                continue;
            }
            picks.push(Self::pick(
                name,
                ("add-adjustment-step", index),
                false,
                cx,
                move |this| {
                    // Every step starts with the core crate's settings for
                    // its operation.
                    let step = operation(name, accepts);
                    this.add_step_layer(step);
                },
            ));
        }
        picks
    }

    /// The layers list's menu that adds a processing tool as an adjustment
    /// layer, right above the selected layer or on top of every layer.
    pub(super) fn add_tool_picks(cx: &mut Context<Self>) -> Vec<super::widgets::Pick> {
        Self::tool_picks("add-tool-layer", cx, |this, step| this.add_step_layer(step))
    }

    /// The narrowband balance: on or off, and its settings, which the canvas
    /// draws at once. It matches OIII, and SII, to H-alpha, each by a curve
    /// resolved from the stretched channels.
    fn balance_block(&self, step: &StepRecord, cx: &mut Context<Self>) -> gpui::Div {
        let id = step.id;
        let StepKind::Operation { settings, .. } = &step.kind else {
            return column();
        };
        let balance = settings["balance"].clone();
        let on = balance.is_object();
        let switch = Self::act(
            if on { "Balance on" } else { "Balance off" },
            "balance-on",
            on,
            cx,
            move |this| {
                let Some((
                    _,
                    StepRecord {
                        kind: StepKind::Operation { settings, .. },
                        ..
                    },
                )) = this.document.step(id)
                else {
                    return;
                };
                let mut settings = settings.clone();
                settings["balance"] = if on {
                    serde_json::Value::Null
                } else {
                    crate::studio_model::starting_balance()
                };
                this.document.set_step_settings(id, settings);
            },
        );
        let sliders = super::panes::BALANCE_CONTROLS
            .iter()
            .enumerate()
            .filter(|_| on)
            .map(|(index, (key, label, low, high))| {
                // The step's own value, or the one Seiza balances with
                // when the step leaves the setting out.
                let value = crate::studio_model::step_setting(
                    flow_operations::NARROWBAND,
                    settings,
                    &format!("{}/{key}", crate::studio_model::BALANCE),
                )
                .unwrap_or(*low);
                self.value_slider(
                    label.to_string(),
                    value,
                    *low,
                    *high,
                    false,
                    SliderId::BalanceParam(index),
                    600 + index,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        column()
            .child(Self::heading("Balance"))
            .child(switch)
            .children(sliders)
            .children(Self::help(
                "Matches OIII, and SII, to H-alpha: each by a curve worked out from the stretched channels, which the canvas draws once it is resolved. Shadow protection keeps the darkest sky as it is.",
            ))
    }

    /// What every step's controls share: on or off, its amount, whether the
    /// canvas draws it, and its mask.
    fn step_controls(
        &self,
        stage: StageKind,
        step: &StepRecord,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let id = step.id;
        let enabled = step.enabled;
        let name = step.kind.name().to_string();
        let masked = step.mask.is_some();
        // A heal of one layer applies where its stroke is, so it has an
        // opacity and no mask of its own.
        let own_heal = matches!(step.kind, StepKind::Heal { .. })
            && matches!(self.selected, Row::LayerStep { .. });
        let slider = match &step.kind {
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == flow_operations::STRETCH
                || operation == flow_operations::OUTPUT_STRETCH =>
            {
                Some(self.stretch_controls(id, settings, cx))
            }
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == crate::tone_step::OPERATION => Some(self.tone_controls(settings, cx)),
            StepKind::Operation {
                operation,
                settings,
                ..
            } if crate::color_steps::is_color_step(operation) => {
                Some(self.color_controls(operation, settings, cx))
            }
            StepKind::Operation {
                operation,
                settings,
                ..
            } if crate::multiscale_step::is_multiscale(operation) => {
                Some(self.multiscale_controls(operation, settings, cx))
            }
            StepKind::Operation {
                operation,
                settings,
                ..
            } if crate::detail_steps::is_detail_step(operation) => {
                Some(self.detail_controls(operation, settings, cx))
            }
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == crate::tone_curve_step::OPERATION => {
                Some(self.curve_controls(id, settings, cx))
            }
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == flow_operations::DECONVOLUTION => {
                Some(self.deconvolution_controls(settings, cx))
            }
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == flow_operations::COLOR_CALIBRATION => {
                Some(self.calibration_controls(id, settings, cx))
            }
            StepKind::Operation { operation, .. } => amount_range(operation).map(|(low, high)| {
                let value = amount(step);
                self.value_slider(
                    "Amount".to_string(),
                    value,
                    low,
                    high,
                    false,
                    SliderId::Amount,
                    300,
                    cx,
                )
            }),
            StepKind::Heal { .. } => None,
        };
        let heal = self.heal_step_options(step, cx);
        column()
            .child(Self::act(
                if enabled { "On" } else { "Off" },
                "step-on",
                enabled,
                cx,
                move |this| {
                    this.document.set_step_enabled(id, !enabled);
                },
            ))
            .children(slider)
            .when(name == flow_operations::STAR_STRETCH, |pane| {
                pane.children(self.star_hdr_sliders(cx))
            })
            .children(heal)
            .when(name == flow_operations::NARROWBAND, |pane| {
                pane.child(self.balance_block(step, cx))
            })
            // A step of a layer or of the picture has an opacity. A step of
            // an input is applied in full.
            .when(
                matches!(stage, StageKind::Combine | StageKind::Finish),
                |pane| {
                    pane.child(self.labelled_slider(
                        format!("{} {:.0}%", opacity_label(), step.opacity * 100.0),
                        SliderId::Opacity,
                        step.opacity,
                        cx,
                    ))
                },
            )
            .when(
                name == flow_operations::COLOR_CALIBRATION
                    && !self.band_info.calibration.is_empty(),
                |pane| {
                    pane.child(Self::note(self.band_info.calibration.clone()))
                        // A picture left uncalibrated for want of a
                        // catalog: Settings installs it.
                        .when(
                            self.calibration_needs_settings(&self.band_info.calibration),
                            |pane| {
                                pane.child(
                                    div().flex().child(Self::open_settings_button(
                                        "calibration-settings",
                                        cx,
                                    )),
                                )
                            },
                        )
                },
            )
            .when(
                !is_drawn(stage, step, &self.band_info)
                    && !(crate::studio_model::is_tool_step(step) && stage != StageKind::Linear),
                |pane| {
                    pane.children(Self::help(
                        "The document records this step. The canvas does not draw it yet.",
                    ))
                },
            )
            .when_some(mask_words(&self.document, &step.mask), |pane, words| {
                pane.child(Self::heading("Mask"))
                    .child(div().text_xs().child(words))
            })
            // An input's tool or deconvolution takes a painted mask, which
            // preparing the picture applies: where it covers, the input
            // keeps its pixels from before the step.
            .when(
                stage == StageKind::Linear && self.input_step_masks(id),
                |pane| {
                    pane.when(step.mask.is_none(), |pane| pane.child(Self::heading("Mask")))
                        .children(Self::help(
                            "Paint with the mask brush where this step should leave the input as it was, such as a small nebula that sharpening would shrink. The mask applies when the picture is prepared: once you put the mask brush down, the tools run on their own, or when you click Run tools if automatic runs are off. The tool's result is kept, so a mask change does not run it again.",
                        ))
                },
            )
            // A step on layers or on the picture can be limited by
            // brightness; an input's steps are baked into the input.
            .when(
                stage != StageKind::Linear && stage != StageKind::Stretch && !own_heal,
                |pane| {
                    pane.when(step.mask.is_none(), |pane| {
                        pane.child(Self::heading("Mask"))
                    })
                    .child(self.range_block(&step.mask, cx))
                },
            )
            .when(masked, |pane| {
                pane.child(Self::act(
                    "Remove mask",
                    "step-unmask",
                    false,
                    cx,
                    move |this| {
                        this.document.clear_step_mask(id);
                    },
                ))
            })
    }

    /// The Color calibration step's controls: the filters and sensor the
    /// stars' colors are predicted through, whether H-alpha, OIII and SII
    /// are calibrated too, and whether the sky is made neutral. They are the
    /// controls PSF Guard's web page shows for the step, with its labels.
    /// A change takes effect when the picture is prepared again.
    fn calibration_controls(
        &self,
        id: Uuid,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::studio_model::{control_value, set_control, shown_controls, ControlKind};
        let operation = flow_operations::COLOR_CALIBRATION;
        // The step is shared by every input; shown from one, it offers that
        // input's filters: narrowband for a line, LRGB for the others.
        let line_input = match &self.selected {
            Row::InputStep { channel, .. } => {
                let base = channel.split('@').next().unwrap_or(channel);
                Some(["ha", "oiii", "sii"].contains(&base))
            }
            _ => None,
        };
        let context = crate::studio_model::ControlContext {
            line_input,
            ..Default::default()
        };
        let mut block = column();
        for control in shown_controls(operation, settings, &context) {
            let current = control_value(operation, settings, &control, &context);
            let path = control.path.clone();
            // Sets the control's setting to `value` and keeps the rest.
            let setter = move |value: serde_json::Value| {
                let path = path.clone();
                move |this: &mut Self| {
                    let Some((_, step)) = this.document.step(id) else {
                        return;
                    };
                    let StepKind::Operation { settings, .. } = &step.kind else {
                        return;
                    };
                    if let Ok(new) = set_control(operation, settings, &path, &value, &context) {
                        this.document.set_step_settings(id, new);
                    }
                }
            };
            block = match &control.kind {
                ControlKind::Choice { choices } => {
                    let picks = choices
                        .iter()
                        .enumerate()
                        .map(|(index, choice)| {
                            Self::pick(
                                choice.label.clone(),
                                (
                                    SharedString::from(format!("calibration-{}", control.id)),
                                    index,
                                ),
                                current.as_str() == Some(choice.value.as_str()),
                                cx,
                                setter(serde_json::Value::from(choice.value.clone())),
                            )
                        })
                        .collect();
                    block.child(Self::field(
                        control.label.clone(),
                        self.menu(format!("calibration-{}", control.id), "Choose", picks, cx),
                    ))
                }
                ControlKind::Switch => {
                    let on = current.as_bool() == Some(true);
                    block.child(div().flex().child(Self::act(
                        format!("{}: {}", control.label, if on { "on" } else { "off" }),
                        SharedString::from(format!("calibration-{}", control.id)),
                        on,
                        cx,
                        setter(serde_json::Value::Bool(!on)),
                    )))
                }
                ControlKind::Slider { .. } => block,
            };
        }
        block.children(Self::help(
            "Selected from an L, R, G or B input, the step shows its LRGB filters: with a set chosen, each star's colors are predicted through the filters and the sensor, from its Gaia spectrum when the Gaia spectra catalog is installed. Selected from an H-alpha, OIII or SII input, it shows the Narrowband filters: choosing them calibrates the lines so that lines of equal flux come out equal, and None leaves the lines as they are. Chroma Sloan takes i′ as red, r′ as green and g′ as blue. The IMX571 is in the ASI2600 and QHY268, the IMX455 in the ASI6200 and QHY600, the IMX585 in the ASI585 and Uranus, the IMX533 in the ASI533 and Saturn, the IMX294 in the ASI294. A change calibrates the picture again when it is prepared: the tools run on their own, or when you click Run tools if automatic runs are off.",
        ))
    }

    /// A Stretch or Output stretch step's controls: which of Seiza's
    /// stretches it is, and that stretch's settings. A step that follows
    /// another Stretch step of the same input stretches what that one left,
    /// as an output stretch stretches what the output stretches before it
    /// left. An output stretch also chooses how it treats the channels.
    fn stretch_controls(
        &self,
        id: Uuid,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let output = self
            .document
            .step(id)
            .is_some_and(|(_, step)| step.kind.name() == flow_operations::OUTPUT_STRETCH);
        let kind = settings["model"]["type"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        // Whether this is the first Stretch step of its input: the one
        // that reads the input as stacked.
        let first = output || self.document.is_first_stretch(id);
        // A layered stretch reads maps of the input as stacked. An output
        // stretch is drawn from samples of the picture, and a later Stretch
        // step from what the one before it left, so neither offers one.
        let layered = crate::studio_model::is_layered_stretch;
        let kinds = STRETCHES
            .iter()
            .enumerate()
            .filter(|(_, (name, _))| !((output || !first) && layered(name)))
            .map(|(index, (name, label))| {
                let (name, settings) = (*name, settings.clone());
                Self::pick(
                    *label,
                    ("stretch-kind", index),
                    name == kind,
                    cx,
                    move |this| {
                        let mut settings = settings.clone();
                        if !settings.is_object() {
                            // A step with no settings starts as a new one.
                            settings = crate::studio_model::starting_settings(if output {
                                flow_operations::OUTPUT_STRETCH
                            } else {
                                flow_operations::STRETCH
                            });
                        }
                        settings["model"] = new_stretch(name);
                        this.document.set_step_settings(id, settings);
                    },
                )
            })
            .collect::<Vec<_>>();
        let known = STRETCHES.iter().any(|(name, _)| *name == kind);
        let mut block = column()
            .child(Self::field(
                "Stretch",
                self.menu("stretch-kind", "Kind", kinds, cx),
            ))
            .when(!known, |block| {
                block.child(Self::note(format!(
                    "This step uses the stretch “{kind}”, which the canvas does not draw."
                )))
            })
            .when(output && layered(&kind), |block| {
                block.child(Self::note(
                    "A layered stretch of the whole picture is not drawn or exported. Choose another kind, or use the layered stretch on the inputs.",
                ))
            })
            .when(!output && !first && layered(&kind), |block| {
                block.child(Self::note(
                    "A layered stretch after another stretch is drawn as a plain curve, without its local contrast. Choose another kind, or make this the input's first Stretch step.",
                ))
            });
        if output {
            block = block.child(self.channels_field(id, settings, cx));
        }
        for (index, (key, label, low, high)) in stretch_settings(&kind).iter().enumerate() {
            // The HDR settings are under the HDR heading.
            if super::panes::is_hdr_setting(key) {
                continue;
            }
            let value = super::panes::stretch_value(&settings["model"], key, *low);
            block = block.child(
                self.value_slider(
                    label.to_string(),
                    value,
                    *low,
                    *high,
                    false,
                    SliderId::StretchParam(index),
                    400 + index,
                    cx,
                )
                .children(self.pick_in_row(
                    SliderId::StretchParam(index),
                    index,
                    cx,
                )),
            );
        }
        // A stretch with no sky floor of its own takes one after it.
        if !output && !kind.starts_with("layered") {
            let floor = super::panes::sky_floor(settings);
            block = block
                .child(self.labelled_slider(
                    format!(
                        "{} {floor:.2}",
                        crate::studio_model::step_control_label(
                            flow_operations::STRETCH,
                            crate::studio_model::SKY_FLOOR
                        )
                    ),
                    SliderId::SkyFloor,
                    (floor / MAX_SKY_FLOOR) as f32,
                    cx,
                ))
                .children(Self::help(
                    "Takes the stretched sky up to this level to black, and stretches the range above it so white stays white, as the layered stretches' Sky floor does. Use it for what background extraction leaves. 0 leaves the stretch as it is.",
                ));
        }
        // Core compression before an input's first stretch, unless that is
        // a layered one, which reads maps of its own (Layered, HDR has its
        // own compression). It works on the input as stacked, so a later
        // Stretch step has none.
        if !output && !kind.starts_with("layered") && !first {
            block = block.child(Self::note(
                "Core compression is set on this input's first Stretch step: it works on the input before any stretch.",
            ));
        }
        if !output && !kind.starts_with("layered") && first {
            let core = crate::studio_model::core_compression(settings);
            let (low, high) = super::panes::CORE_THRESHOLD;
            let core_label = |key: &str| {
                crate::studio_model::step_control_label(
                    flow_operations::STRETCH,
                    &format!("{}/{key}", crate::studio_model::CORE_COMPRESSION),
                )
            };
            block = block
                .child(Self::heading("Core compression"))
                .child(self.labelled_slider(
                    format!("{} {:.2}", core_label("amount"), core.amount),
                    SliderId::CoreAmount,
                    core.amount as f32,
                    cx,
                ))
                .when(core.amount > 0.0, |block| {
                    block
                        .child(self.labelled_slider(
                            format!("{} {:.0}σ", core_label("threshold"), core.threshold),
                            SliderId::CoreThreshold,
                            ((core.threshold / low).ln() / (high / low).ln()) as f32,
                            cx,
                        ))
                        .child(self.labelled_slider(
                            format!("{} {:.0} px", core_label("scale"), core.scale),
                            SliderId::CoreScale,
                            (core.scale.ln() / 256f64.ln()) as f32,
                            cx,
                        ))
                })
                .children(Self::help(
                    "Brings a bright core's broad glow down before the stretch, so the stretch can show more inside it. Structure smaller than Size keeps its contrast. Threshold is how far above the background, in noise sigmas, the compression starts. 0 leaves the stretch as it is.",
                ));
        }
        // A generalized hyperbolic stretch has HDR settings of its own. They
        // act where the stretch continues into the headroom: on an input's
        // first Stretch step.
        let own_hdr = kind == "ghs" && !output && first;
        if own_hdr && self.document.headroom.is_none() {
            block = block.child(Self::heading("HDR")).child(Self::note(
                "Headroom from and Headroom amount shape this stretch above white. They need an HDR picture. To set them, turn on HDR in the top bar or under Final picture.",
            ));
        }
        if own_hdr && self.document.headroom.is_some() {
            let knee = f64::from(
                self.document
                    .hdr_knee
                    .unwrap_or(crate::tone_step::DEFAULT_HDR_KNEE),
            );
            let own_start = settings["model"][super::panes::GHS_HEADROOM_START].is_number();
            block = block.child(Self::heading("HDR"));
            for (index, (key, label, low, high)) in stretch_settings(&kind).iter().enumerate() {
                if !super::panes::is_hdr_setting(key) {
                    continue;
                }
                block = block.child(
                    self.value_slider(
                        label.to_string(),
                        super::panes::ghs_hdr_value(&settings["model"], key, knee),
                        *low,
                        *high,
                        false,
                        SliderId::StretchParam(index),
                        400 + index,
                        cx,
                    )
                    .children(self.pick_in_row(
                        SliderId::StretchParam(index),
                        index,
                        cx,
                    )),
                );
            }
            block = block
                .child(Self::note(if own_start {
                    "This stretch leaves for the headroom at its own Headroom from. The picture's Knee does not move it."
                } else {
                    "This stretch leaves for the headroom at the picture's Knee, until you set Headroom from."
                }))
                .children(Self::help(
                    "Headroom from is a brightness this stretch receives, between its Black point (0) and its White point (1). Up to that brightness the curve is the one the settings above describe. Above it, the curve continues into the picture's headroom with no step or kink, up to the input's brightest sample. A lower start gives a bright core more of the headroom and more contrast there. Headroom amount is how far into the headroom the brightest sample goes: at 1 it reaches the top of the headroom, at 0.5 half of the headroom's stops, and at 0 it ends at white, so nothing in this input is brighter than white.",
                ));
            if own_start {
                let settings = settings.clone();
                block = block.child(Self::act(
                    "Use the picture's Knee",
                    "ghs-headroom-start-clear",
                    false,
                    cx,
                    move |this| {
                        let mut settings = settings.clone();
                        if let Some(model) = settings["model"].as_object_mut() {
                            model.remove(super::panes::GHS_HEADROOM_START);
                        }
                        this.document.set_step_settings(id, settings);
                    },
                ));
            }
        }
        // In an HDR picture every other stretch continues into the headroom
        // above the picture's knee, shown here where the core is worked on.
        if self.document.headroom.is_some() && kind != "layered-hdr" && !own_hdr {
            block = block
                .child(Self::heading("HDR"))
                .child(self.knee_slider(cx))
                .children(Self::help(
                    "Above the knee, this stretch continues into the picture's headroom, up to the band's brightest sample. A lower knee gives the bright core more of the headroom and more contrast there. The knee is the picture's, so it moves every stretch.",
                ));
        }
        block.child(Self::act(
            "Add stretch",
            "stretch-add",
            false,
            cx,
            move |this| {
                let Some((stage, step)) = this.document.step(id) else {
                    return;
                };
                let band = step.band.clone();
                let output = step.kind.name() == flow_operations::OUTPUT_STRETCH;
                let Some(at) = this
                    .document
                    .stage(stage)
                    .steps
                    .iter()
                    .position(|other| other.id == id)
                else {
                    return;
                };
                let mut next = if output {
                    output_stretch_step()
                } else {
                    stretch_step(&this.document, band.as_deref())
                };
                next.band = band.clone();
                let new = next.id;
                if this.document.insert_step(stage, at + 1, next).is_ok() {
                    match &this.selected {
                        Row::InputStep { channel, .. } => {
                            this.selected = Row::InputStep {
                                channel: channel.clone(),
                                step: new,
                            };
                        }
                        Row::Finish(_) => this.selected = Row::Finish(new),
                        _ => {}
                    }
                }
            },
        ))
        .children(Self::help(if output {
            "Output stretches apply in order to the combined picture. Each is resolved from what the one before it left."
        } else {
            "Stretches of one input apply in order. Each is resolved from what the one before it left."
        }))
    }

    /// A Tone and color step's controls: Camera Raw's Basic sliders.
    fn tone_controls(&self, settings: &serde_json::Value, cx: &mut Context<Self>) -> gpui::Div {
        let tone = crate::tone_step::from_settings(settings);
        let values = [
            tone.exposure,
            tone.contrast,
            tone.highlights,
            tone.shadows,
            tone.whites,
            tone.blacks,
            tone.texture,
            tone.clarity,
            tone.dehaze,
            tone.vibrance,
            tone.saturation,
        ];
        let mut block = column();
        for (index, ((_, label, low, high), value)) in
            seiza_compose::tone::CONTROLS.iter().zip(values).enumerate()
        {
            // Camera Raw's Presence group: Texture, Clarity and Dehaze, then
            // Vibrance and Saturation.
            if index == 6 {
                block = block.child(Self::heading("Presence"));
            }
            block = block.child(self.value_slider(
                label.to_string(),
                value,
                *low,
                *high,
                true,
                SliderId::FinishParam(index),
                700 + index,
                cx,
            ));
        }
        block.children(Self::help(
            "Exposure, Contrast, Highlights, Shadows, Whites and Blacks change the brightness and keep each pixel's color. Whites up and Blacks down clip more of the picture to white and to black. Highlights and Shadows move the tones of each area and keep the detail in it, so a star stays as bright above a lifted sky. Texture raises or lowers fine detail, Clarity the contrast of larger structures in the midtones, and Dehaze takes away a gray veil such as sky glow while keeping colored nebulae. When the picture is HDR (turn on HDR in the top bar or under Final picture), the brightest areas keep their place above SDR white instead of clipping; raise Exposure or Whites to put more there.",
        ))
    }

    /// A Color mixer or Color grading step's controls: three sliders for
    /// each color or tonal range, a section each, and a grading's Blending
    /// and Balance. A color mixer's sections start collapsed, with the
    /// values that are not 0 in each section's title.
    fn color_controls(
        &self,
        operation: &str,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::color_steps::{controls, GRADING, GRADING_GROUPS, MIXER_GROUPS};
        let grading = operation == GRADING;
        let all = controls(operation);
        let values: Vec<f32> = all.iter().map(|control| control.value(settings)).collect();
        let groups: &[crate::color_steps::Group] = if grading {
            &GRADING_GROUPS
        } else {
            &MIXER_GROUPS
        };
        let mut block = column();
        for (at, group) in groups.iter().enumerate() {
            let first = at * 3;
            let own: Vec<(usize, crate::color_steps::Control, f32)> = (first..first + 3)
                .map(|index| (index, all[index].clone(), values[index]))
                .collect();
            // What the group changes, for a section that is collapsed. A
            // grading's hue changes nothing while its saturation is 0.
            let set: Vec<String> = own
                .iter()
                .filter(|(_, control, value)| {
                    *value != control.default && !(grading && control.is_hue())
                })
                .map(|(_, control, value)| control.labelled(*value).to_lowercase())
                .collect();
            let title = if set.is_empty() {
                group.label.to_string()
            } else {
                format!("{}: {}", group.label, set.join(", "))
            };
            block =
                block.child(
                    self.section(group.section, title, grading, cx, move |this, cx| {
                        let mut sliders = column();
                        for (index, control, value) in own {
                            sliders = sliders.child(this.labelled_slider(
                                control.labelled(value),
                                SliderId::FinishParam(index),
                                control.position(value),
                                cx,
                            ));
                        }
                        sliders
                    }),
                );
        }
        if grading {
            for index in [12, 13] {
                block = block.child(self.labelled_slider(
                    all[index].labelled(values[index]),
                    SliderId::FinishParam(index),
                    all[index].position(values[index]),
                    cx,
                ));
            }
            return block.children(Self::help(
                "Shadows, Midtones and Highlights each tint one part of the brightness range; Whole picture tints every pixel. Hue is the tint's color on the color wheel: 0 red, 60 yellow, 120 green, 180 cyan, 240 blue, 300 magenta. Saturation is the tint's strength: at 0 there is no tint, whatever the hue. Luminance brightens or darkens that part by up to half a stop. Blending sets how far the three parts overlap: low keeps each tint to its own tones, high spreads all three across most of the picture. Balance moves the boundary between them: above 0 more of the picture counts as highlights, below 0 as shadows. A tint keeps each pixel's brightness. In an HDR picture, areas above SDR white count as highlights and are not clipped.",
            ));
        }
        block.children(Self::help(
            "Each color has three controls, which change the colors near it. A color between two of them takes some of both, so no edge shows in a gradient. Hue turns the color toward the next one in the list at 1 (red toward orange) and toward the one before at -1 (red toward magenta). Saturation below 0 makes the color grayer, gray at -1; above 0, more vivid. Luminance brightens or darkens the color by up to one stop, and leaves grays as they are. A change of hue or saturation keeps each pixel's brightness. In an HDR picture, areas above SDR white change the same way and are not clipped.",
        ))
    }

    /// A White balance or an Unsharp mask step's controls: a slider each.
    fn detail_controls(
        &self,
        operation: &str,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::detail_steps::{controls, WHITE_BALANCE};
        let mut block = column();
        for (index, control) in controls(operation).into_iter().enumerate() {
            let value = control.value(settings);
            block = block.child(self.labelled_slider(
                control.labelled(value),
                SliderId::FinishParam(index),
                control.position(value),
                cx,
            ));
        }
        block.children(Self::help(if operation == WHITE_BALANCE {
            "Changes the balance of red, green and blue. Temperature below 0 makes the picture bluer and above 0 yellower. Tint below 0 makes it greener and above 0 more magenta. Each control at 1 is a change of one and a half stops between the channels. Both at 0 leave the picture as it is, and opposite settings undo each other exactly. In an HDR picture, areas above SDR white change the same way and are not clipped."
        } else {
            "Sharpens the picture's brightness and keeps each pixel's color. Amount is how much detail is added: 1 adds it once, and 0 changes nothing. Radius is the size of the detail, in pixels of the picture. Threshold leaves differences smaller than it unsharpened, which keeps noise in the sky from being sharpened. Masking limits the sharpening to edges: at 0 it applies everywhere, and at 1 only to the strongest edges. For larger structure, use Clarity in Tone and color."
        }))
    }

    /// A Multiscale HDR or HDR to SDR step's controls: a slider each, with
    /// an eyedropper on Starts at, which is a brightness of the picture.
    fn multiscale_controls(
        &self,
        operation: &str,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::multiscale_step::{controls, STARTS_AT, TO_SDR};
        let to_sdr = operation == TO_SDR;
        let hdr = self.document.headroom.is_some();
        let mut block = column();
        for (index, control) in controls(operation).into_iter().enumerate() {
            let value = control.value(settings);
            let slider = SliderId::FinishParam(index);
            let row =
                self.labelled_slider(control.labelled(value), slider, control.position(value), cx);
            block = block.child(if control.key == STARTS_AT {
                row.children(self.pick_in_row(slider, 300 + index, cx))
            } else {
                row
            });
        }
        if to_sdr {
            return block
                .when(!hdr, |block| {
                    block.child(Self::note(
                        "This picture is not HDR, so little of it is brighter than white. HDR to SDR changes only what is.",
                    ))
                })
                .children(Self::help(
                    "Brings the areas of an HDR picture that are brighter than white back under white and keeps the fine detail in them, where clipping at white would flatten it. Starts at is the brightness, beneath white, where compression begins: darker areas stay as they are. Scale is the size, in pixels of the picture, above which structure counts as large-scale; smaller structure is detail and is kept. Detail strengthens the detail in the compressed areas; at 0 the detail keeps the contrast it had. Nothing beneath this layer is brighter than white after it. The eyedropper sets Starts at from a click on the picture.",
                ));
        }
        block
            .when(!hdr, |block| {
                block.child(Self::note(
                    "This picture is not HDR, so the step compresses bright areas beneath white whatever Into headroom is. To lift them above white, turn on HDR in the top bar or under Final picture.",
                ))
            })
            .children(Self::help(
                "Changes the large-scale brightness of the bright areas of the picture, such as a nebula's or a galaxy's core, and keeps the fine detail in them. Amount sets how far the brightness moves; at 0 the step changes nothing. Starts at is the brightness where the step begins: darker areas stay as they are. Scale is the size, in pixels of the picture, above which structure counts as large-scale; smaller structure is detail and is kept. Detail strengthens the detail where the brightness moved; at 0 the detail keeps the contrast it had. Into headroom chooses where the change goes: at 0 the bright areas are compressed beneath white, as PixInsight's HDRMultiscaleTransform compresses them; at 1 they rise above white into the HDR headroom; between, some of each. The eyedropper sets Starts at from a click on the picture.",
            ))
    }

    /// How an output stretch treats the channels: one curve for all three,
    /// a curve for each, or one curve for the luminance that keeps each
    /// pixel's color.
    fn channels_field(
        &self,
        id: Uuid,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // The step's own treatment of color, or Seiza's when it has none.
        let filled =
            crate::studio_model::filled_settings(flow_operations::OUTPUT_STRETCH, settings);
        let current = filled["color_strategy"].as_str().unwrap_or_default();
        let mut choices = Self::segmented();
        for (index, (strategy, label)) in crate::studio_model::COLOR_STRATEGIES
            .into_iter()
            .enumerate()
        {
            let settings = settings.clone();
            choices = choices.child(Self::act(
                label,
                ("stretch-channels", index),
                strategy == current,
                cx,
                move |this| {
                    let mut settings = settings.clone();
                    settings["color_strategy"] = strategy.into();
                    this.document.set_step_settings(id, settings);
                },
            ));
        }
        // The three choices do not fit beside a label, so they have a line
        // of their own.
        column()
            .child(Self::heading(crate::studio_model::step_control_label(
                flow_operations::OUTPUT_STRETCH,
                "color_strategy",
            )))
            .child(choices)
            .children(Self::help(
            "Linked: one curve stretches red, green and blue. Each channel: Seiza resolves a separate curve for red, green and blue, which neutralizes a colored background. Luminance: one curve stretches the brightness and each pixel keeps its color.",
        ))
    }

    // ---- one inspector per kind of row ----------------------------------

    /// The head of a group of inputs, such as R, G and B or their stars.
    /// The canvas shows its first input after its steps.
    fn inspect_input_group(&self, band: &str, first: &str, _cx: &mut Context<Self>) -> AnyElement {
        let row = Row::InputGroup {
            band: band.to_string(),
            first: first.to_string(),
        };
        let name = row.name(&self.document).unwrap_or_default();
        column()
            .child(Self::title(
                name,
                format!(
                    "A group of inputs: {}. The canvas shows {} after its steps.",
                    row.words(&self.document),
                    channel_label(first)
                ),
            ))
            .children(Self::help(
                "The steps listed right under the group apply to each of its inputs; a tool there runs on them combined into one color image. Each input lists the steps that are its own beneath it. Applies to on any step moves it between one input, the group and every input.",
            ))
            .into_any_element()
    }

    /// The head of an input's group: the input as a whole. What its file
    /// is belongs to its Stack row ([`Self::inspect_input_stack`]).
    fn inspect_input(&self, channel: &str, cx: &mut Context<Self>) -> AnyElement {
        let label = channel_label(channel);
        let steps = input_steps(&self.document, channel);
        let on = steps
            .iter()
            .filter(|listed| {
                self.document
                    .step(listed.id)
                    .is_some_and(|(_, step)| step.enabled)
            })
            .count();
        let applied = match (steps.len(), on) {
            (0, _) => "It has no steps, so the layers receive it as stacked.".to_string(),
            (all, on) if all == on => format!(
                "The canvas shows it after its {}, as the layers receive it.",
                super::panes::counted(all, "step")
            ),
            (all, on) => format!(
                "The canvas shows it after the {on} of its {} that are on, as the layers receive it.",
                super::panes::counted(all, "step")
            ),
        };
        let stack = stack_label(channel);
        column()
            .child(Self::title(format!("{label} input"), applied))
            .children(Self::help(format!(
                "Its steps are listed under it, the last to run on top. {stack}, the bottom row, shows it before any step."
            )))
            .child(self.routes_block(channel, cx))
            .children(self.stars_stretch_block(channel, cx))
            .children(self.continuum_block(channel, cx))
            .children(self.deconvolution_block(channel, cx))
            .child(self.tools_block(channel, cx))
            .child(self.zoom_notes(channel))
            .into_any_element()
    }

    /// The bottom row of an input's group: the input before any step, and
    /// what is known of its file. The row has no switch and cannot be moved
    /// or removed, so there is nothing here to change.
    fn inspect_input_stack(&self, channel: &str, _cx: &mut Context<Self>) -> AnyElement {
        let label = channel_label(channel);
        let (title, what) = if let Some(input) = channel.strip_suffix("@stars") {
            (
                stack_label(channel),
                format!(
                    "The stars a star removal took out of {}, before any step of their own. They are made when the tools run.",
                    channel_label(input)
                ),
            )
        } else if let Some(input) = channel.strip_suffix("@line") {
            (
                stack_label(channel),
                format!(
                    "{} with the continuum under it subtracted, before any step of its own. It is made when the tools run.",
                    channel_label(input)
                ),
            )
        } else {
            (
                format!("{label} stack"),
                "The channel stack as it was made, before any step. Every step of this input starts from it, so this row has no switch and cannot be moved or removed.".to_string(),
            )
        };
        // The stars and the line of an input come from that input's file.
        let of = channel.split('@').next().unwrap_or(channel);
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        let mut facts = vec![format!("Input: {}", channel_label(of))];
        if width > 0 && height > 0 {
            facts.push(format!("{width} × {height} pixels"));
        }
        let recorded = self.stack_facts_of(of);
        // The facts are read within a moment of the row being selected.
        // Until then nothing is known about the folder's list.
        let unlisted = recorded.is_none() && self.stack_facts_read();
        if let Some(recorded) = recorded {
            facts.extend(stack_fact_lines(recorded));
        }
        column()
            .child(Self::title(title, what))
            .child(Self::heading("File"))
            .children(facts.into_iter().map(|line| div().text_xs().child(line)))
            .when(unlisted, |pane| {
                pane.child(Self::note(
                    "This picture's folder does not list the stack's file: a picture opened from a server reads the server's stacks.",
                ))
            })
            .into_any_element()
    }

    /// For an input as stacked: its Deconvolution step, or a button that
    /// adds one. The stars and the line taken out of an input have none.
    fn deconvolution_block(&self, channel: &str, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if channel.contains('@') {
            return None;
        }
        let own: Option<Uuid> = self
            .document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|step| {
                step.band.as_deref() == Some(channel)
                    && step.kind.name() == flow_operations::DECONVOLUTION
            })
            .map(|step| step.id);
        let channel = channel.to_string();
        Some(
            column()
                .child(Self::heading("Deconvolution"))
                .child(match own {
                    None => Self::act("Add deconvolution", "add-deconvolution", false, cx, move |this| {
                        this.add_deconvolution(&channel)
                    }),
                    Some(step) => Self::act("Show Deconvolution settings", "show-deconvolution", false, cx, move |this| {
                        this.selected = Row::InputStep {
                            channel: channel.clone(),
                            step,
                        };
                    }),
                })
                .children(Self::help(
                    "Sharpens this input before its tools and its stretch, with Seiza's damped Richardson–Lucy deconvolution. It runs when the tools run; the toolbar lists the input until then.",
                )),
        )
    }

    /// A Deconvolution step's settings, each a slider.
    fn deconvolution_controls(
        &self,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut block = column();
        for (index, (key, label, low, high)) in
            super::panes::DECONVOLUTION_SETTINGS.iter().enumerate()
        {
            let value = super::panes::deconvolution_value(settings, key, *low);
            let words = match *key {
                "psf_fwhm_pixels" => format!("{label} {value:.1} px"),
                "iterations" => format!("{label} {value:.0}"),
                "noise_fraction" => format!("{label} {value:.4}"),
                _ => format!("{label} {value:.2}"),
            };
            block = block.child(self.labelled_slider(
                words,
                SliderId::DeconvolutionParam(index),
                ((value - low) / (high - low)).clamp(0.0, 1.0) as f32,
                cx,
            ));
        }
        block.children(Self::help(
            "Star width is the full width at half maximum of the stars in this stack, in pixels: measure a few unsaturated stars. Passes and Amount set how far the picture is sharpened; Amount blends the sharpened picture into the stack. Noise floor damps changes smaller than that share of the range, and Max change limits each pass. Check bright stars for dark rings, and lower Amount or Passes if they show. A change runs when the tools run.",
        ))
    }

    /// For the stars a tool took out of an input, how they are stretched:
    /// by a Star stretch, as their input, or with a Stretch step of their
    /// own.
    fn stars_stretch_block(&self, channel: &str, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let input = channel.strip_suffix("@stars")?.to_string();
        let star_stretch = self.star_stretch();
        // The stars a Star stretch would stretch with these.
        let together =
            crate::studio_model::nesting_group(&self.document, channel).map(|(_, members)| {
                members
                    .iter()
                    .map(|member| channel_label(member))
                    .collect::<Vec<_>>()
                    .join(", ")
            });
        let by_star_stretch =
            crate::studio_model::stars_follow_star_stretch(&self.document, &input);
        let own: Option<Uuid> = self
            .document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .find(|step| {
                step.band.as_deref() == Some(channel)
                    && step.kind.name() == flow_operations::STRETCH
            })
            .map(|step| step.id);
        let as_input = !by_star_stretch && own.is_none();
        let (follows, owns) = (channel.to_string(), channel.to_string());
        let source = input.clone();
        let choices = Self::segmented()
            .child(Self::act(
                "Star stretch",
                "stars-star-stretch",
                by_star_stretch,
                cx,
                |this| this.use_star_stretch(true),
            ))
            .child(Self::act(
                "As the input",
                "stars-follow",
                as_input,
                cx,
                move |this| {
                    this.use_star_stretch(false);
                    if let Some(id) = this.own_stars_stretch(&follows) {
                        this.document.remove_step(id);
                    }
                },
            ))
            .child(Self::act(
                "Own Stretch step",
                "stars-own-stretch",
                !by_star_stretch && own.is_some(),
                cx,
                move |this| {
                    this.use_star_stretch(false);
                    if this.own_stars_stretch(&owns).is_none() {
                        this.give_stars_a_stretch(&owns, &source);
                    }
                },
            ));
        let label = channel_label(&input);
        let help = if by_star_stretch {
            match &together {
                Some(together) => format!("Star stretch brightens the stars by Amount and keeps each star's color. It stretches {together} together, so the choice is the same for each of them. To stretch these stars alone, select the Star stretch step and change Applies to."),
                None => "Star stretch brightens the stars by Amount.".to_string(),
            }
        } else if own.is_some() {
            "These stars have a Stretch step of their own, which changes without changing the nebula. Select it under the stars' input to set it.".to_string()
        } else {
            format!(
                "These stars are stretched as {label} is, so they go back as they were taken out."
            )
        };
        // The store keeps the stars one way for the Star stretch and
        // another without it.
        let rerun = Some(
            "A change to or from Star stretch prepares the stars again, which takes a few seconds: the tools run on their own, or when you click Run tools if automatic runs are off.",
        );
        Some(
            column()
                .child(Self::field("Stretch", choices))
                .children(
                    star_stretch
                        .filter(|_| by_star_stretch)
                        .map(|(_, _, amount)| {
                            self.labelled_slider(
                                format!("Amount {amount:.1}"),
                                SliderId::StarStretch,
                                amount / 8.0,
                                cx,
                            )
                        }),
                )
                .children(if by_star_stretch {
                    self.star_hdr_sliders(cx)
                } else {
                    Vec::new()
                })
                .children(Self::help(help))
                .children(rerun.and_then(Self::help)),
        )
    }

    /// The Stretch step of the stars `channel` alone, when they have one.
    fn own_stars_stretch(&self, channel: &str) -> Option<Uuid> {
        self.document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .find(|step| {
                step.band.as_deref() == Some(channel)
                    && step.kind.name() == flow_operations::STRETCH
            })
            .map(|step| step.id)
    }

    /// While the picture is HDR, the Star stretch's sliders for how its
    /// stars rise above white: Headroom from, the stars' brightness where
    /// they start to, and Headroom amount, how far toward the picture's
    /// peak the brightest star goes. None for an SDR picture or with no
    /// Star stretch.
    pub(super) fn star_hdr_sliders(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some((id, _, _)) = self.star_stretch() else {
            return Vec::new();
        };
        if self.document.headroom.is_none() {
            return Vec::new();
        }
        let knee = self
            .document
            .hdr_knee
            .unwrap_or(crate::studio_model::DEFAULT_HDR_KNEE);
        let settings = match self.document.step(id).map(|(_, step)| &step.kind) {
            Some(StepKind::Operation { settings, .. }) => settings.clone(),
            _ => return Vec::new(),
        };
        let (from, amount) = crate::studio_model::star_hdr(&settings, f64::from(knee));
        let mut sliders = vec![
            Self::heading("HDR").into_any_element(),
            self.labelled_slider(
                format!("Headroom from {from:.2}"),
                SliderId::StarHeadroomFrom,
                ((from - 0.1) / 0.85) as f32,
                cx,
            )
            .into_any_element(),
            self.labelled_slider(
                format!("Headroom amount {:.0}%", amount * 100.0),
                SliderId::StarHeadroomAmount,
                amount as f32,
                cx,
            )
            .into_any_element(),
        ];
        sliders.extend(
            Self::help(
                "Stars brighter than Headroom from take more light, up to Headroom amount of the picture's headroom at 100%; at 0% the stars end at white. Lower Headroom from to take fainter stars, and more of each star's glow, above white.",
            )
            .map(IntoElement::into_any_element),
        );
        sliders
    }

    /// For a group of layers that shows stars: whether a Star stretch
    /// stretches them, with its amount.
    fn group_star_stretch_block(
        &self,
        layer: &LayerRecord,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if layer.source != LayerSource::Group {
            return None;
        }
        self.stars_shown_by(layer)?;
        let on = self.document.group_members(layer.id).any(|member| {
            matches!(&member.source, LayerSource::Band { band }
            if band.strip_suffix("@stars").is_some_and(|input| {
                crate::studio_model::stars_follow_star_stretch(&self.document, input)
            }))
        });
        let amount = self.star_stretch().map(|(_, _, amount)| amount);
        Some(
            column()
                .child(Self::field(
                    "Stretch",
                    Self::segmented()
                        .child(Self::act(
                            "Star stretch",
                            "group-star-stretch",
                            on,
                            cx,
                            |this| this.use_star_stretch(true),
                        ))
                        .child(Self::act(
                            "Each input's",
                            "group-stars-inputs",
                            !on,
                            cx,
                            |this| this.use_star_stretch(false),
                        )),
                ))
                .children(amount.filter(|_| on).map(|amount| {
                    self.labelled_slider(
                        format!("Amount {amount:.1}"),
                        SliderId::StarStretch,
                        amount / 8.0,
                        cx,
                    )
                }))
                .children(if on {
                    self.star_hdr_sliders(cx)
                } else {
                    Vec::new()
                })
                .children(Self::help(if on {
                    "Star stretch brightens the stars of the group's inputs together by Amount and keeps each star's color."
                } else {
                    "Each input's stars are stretched as that input is, or by a Stretch step of their own: select the stars' input, under Stars and lines, to choose."
                }))
                .children(Self::help(
                    "A change to or from Star stretch prepares the stars again, which takes a few seconds: the tools run on their own, or when you click Run tools if automatic runs are off.",
                )),
        )
    }

    /// Gives the stars `channel` a Stretch step of their own, a copy of
    /// their input's, and selects it.
    fn give_stars_a_stretch(&mut self, channel: &str, input: &str) {
        let source = self
            .document
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .rposition(|step| {
                step.band.as_deref() == Some(input) && step.kind.name() == flow_operations::STRETCH
            });
        let Some(at) = source else {
            return;
        };
        let mut step = StepRecord::new(
            self.document.stage(StageKind::Stretch).steps[at]
                .kind
                .clone(),
        );
        step.band = Some(channel.to_string());
        let id = step.id;
        if self
            .document
            .insert_step(StageKind::Stretch, at + 1, step)
            .is_ok()
        {
            self.selected = Row::InputStep {
                channel: channel.to_string(),
                step: id,
            };
        }
    }

    /// For an emission line: whether the continuum under it is subtracted,
    /// which adds the line as an input of its own.
    fn continuum_block(&self, channel: &str, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if !["ha", "oiii", "sii"].contains(&channel) {
            return None;
        }
        let on = self.continuum_step().is_some();
        Some(
            column()
                .child(Self::field(
                    "Continuum",
                    Self::segmented()
                        .child(Self::act("Keep", "continuum-keep", !on, cx, |this| {
                            this.set_continuum(false)
                        }))
                        .child(Self::act("Subtract", "continuum-subtract", on, cx, |this| {
                            this.set_continuum(true)
                        })),
                ))
                .children(Self::help(
                    "Subtract applies to Ha, OIII and SII together. It fits the broadband light under each line from the R, G and B stacks and adds each line without that light as an input, such as Ha line. Run tools to prepare the store with them.",
                )),
        )
    }

    fn inspect_input_step(&self, channel: &str, id: Uuid, cx: &mut Context<Self>) -> AnyElement {
        self.inspect_step(StepAt::Input { channel, id }, cx)
    }

    fn inspect_band_layer(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> AnyElement {
        let id = layer.id;
        let LayerSource::Band { band } = &layer.source else {
            return div().into_any_element();
        };
        let (hue, saturation, _) = hue_of(layer.color.unwrap_or([1.0; 3]));
        let colored = layer.blend != BlendMode::Luminance;
        let inputs = self
            .showable()
            .into_iter()
            .enumerate()
            .map(|(index, channel)| {
                let on = channel == *band;
                Self::pick(
                    channel_label(&channel),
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
        column()
            .child(Self::title(
                layer.name.clone(),
                "A layer of the picture: one input, in one color.",
            ))
            .child(self.shows_block(
                "Only shows this layer's input, in gray, without its color, opacity or blend.",
                cx,
            ))
            .child(Self::field(
                "Input",
                self.menu("layer-input", "Input", inputs, cx),
            ))
            .when(colored, |pane| {
                pane.child(Self::heading("Color"))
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
            .child(self.labelled_slider(
                format!("{} {:.0}%", opacity_label(), layer.opacity * 100.0),
                SliderId::Opacity,
                layer.opacity,
                cx,
            ))
            .children(self.group_star_stretch_block(layer, cx))
            .children(self.star_reduction_block(layer, cx))
            .child(self.blend_block(layer, cx))
            .child(self.mask_block(layer, cx))
            .child(self.shared_mask_block(layer, cx))
            .child(Self::heading("Clipping"))
            .child(Self::act(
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
            ))
            .children(Self::help(
                "A clipped layer shows only inside the mask of the layer beneath it, and not at all while that layer is hidden.",
            ))
            .child(Self::divider())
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
                "A tool here runs on this layer alone, as its stretch and its edits before the tool leave it, when the tools run. The stars a star removal takes out go back right after it.",
            ))
            .child(Self::row_block(
                "Layer",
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
                    Some(Self::act(
                        "Remove",
                        "layer-remove",
                        false,
                        cx,
                        move |this| {
                            this.document.remove_layer(id);
                            this.selected = Row::Combined;
                        },
                    ))]
                .into_iter()
                .flatten()
                .map(IntoElement::into_any_element)
                .collect(),
                LAYER_ORDER_HELP,
            ))
            .into_any_element()
    }

    /// Buttons that move a layer, or a group with its members, one place
    /// up or down the stack, as the list shows it.
    /// The buttons that move a layer up or down among the layers.
    fn order_block(&self, id: Uuid, cx: &mut Context<Self>) -> gpui::Div {
        wrap()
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
        heading: &'static str,
        order: Option<gpui::Div>,
        actions: Vec<AnyElement>,
        help: &'static str,
    ) -> gpui::Div {
        let moves = order.is_some();
        column()
            .child(Self::divider())
            .child(Self::heading(heading))
            .children(order.map(|order| Self::field("Order", order)))
            .child(wrap().children(actions))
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
                Self::segmented()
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
    ) -> Option<gpui::Div> {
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
        Some(wrap().child(up).child(down))
    }

    /// The Star reduction slider, for a layer that shows stars a tool took
    /// out of an input, or a group with such layers.
    fn star_reduction_block(
        &self,
        layer: &LayerRecord,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let is_stars = |layer: &LayerRecord| matches!(&layer.source, LayerSource::Band { band } if band.ends_with("@stars"));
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
            "Makes the group's stars smaller: at 100% each star is drawn at about half its size, bright cores are dimmed more than faint stars, and the faintest stars fade out. The stars of its layers are reduced together, so their colors keep. Each new amount works out the reduced stars from the whole image, which takes a moment."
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
        column()
            .child(Self::title(
                layer.name.clone(),
                format!(
                    "A group of {}. Its layers blend together on their own, then with the layers beneath as one layer.",
                    super::panes::counted(members, "layer")
                ),
            ))
            .child(self.shows_block(
                "Only shows the group's layers blended together, in color, without the layers beneath.",
                cx,
            ))
            .children(Self::help(
                "Drag a layer onto the group, or into the gap under one of its layers, to add it. Drag it out to remove it.",
            ))
            .child(self.labelled_slider(
                format!("{} {:.0}%", opacity_label(), layer.opacity * 100.0),
                SliderId::Opacity,
                layer.opacity,
                cx,
            ))
            .children(self.group_star_stretch_block(layer, cx))
            .children(self.star_reduction_block(layer, cx))
            .child(self.blend_block(layer, cx))
            .child(self.palette_block(Some(id), cx))
            .child(self.mask_block(layer, cx))
            .child(self.shared_mask_block(layer, cx))
            .child(Self::divider())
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
            .child(Self::heading("How its layers blend"))
            .child(Self::act(
                if pass_through {
                    "Layers pass through"
                } else {
                    "Layers blend together first"
                },
                "pass-through",
                pass_through,
                cx,
                move |this| {
                    if let Some(group) = this.document.layer_mut(id) {
                        group.pass_through = !pass_through;
                    }
                },
            ))
            .children(Self::help(
                "Passing through, each layer blends straight onto the layers beneath the group, as if it were not grouped; the group's opacity and masks still limit each one, and its own adjustments do not apply.",
            ))
            .child(Self::act(
                if clipped { "Clipped" } else { "Not clipped" },
                "group-clipped",
                clipped,
                cx,
                move |this| {
                    if let Some(group) = this.document.layer_mut(id) {
                        group.clipped = !clipped;
                    }
                },
            ))
            .children(Self::help(
                "A clipped group shows only inside the mask of the layer beneath it, and not at all while that layer is hidden.",
            ))
            .children(self.stretch_place_block(layer, cx))
            .child(Self::row_block(
                "Group",
                Some(self.order_block(id, cx)),
                [
                    Some(Self::act("Ungroup", "ungroup", false, cx, move |this| {
                        this.document.ungroup(id);
                        this.selected = Row::Combined;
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
                .map(IntoElement::into_any_element)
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
            .child(Self::field(
                "Mask",
                self.menu("layer-mask", "None", masks, cx),
            ))
            .child(Self::field("", Self::act(
                "New mask",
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
            )))
            .children(Self::help(
                "A shared mask follows the signal of one or two inputs. Choosing a third replaces the one chosen first. Several layers can be behind the same mask, or its inverse.",
            ))
            .when(painted || layer.painted_too.is_some(), |pane| {
                pane.children(Self::help(
                    "A painted mask stays with a shared mask: the layer shows only where both let it.",
                ))
            })
            .when_some(used, |pane, (mask, inverted)| {
                let set = move |this: &mut Self, inverted: bool| {
                    this.document
                        .set_layer_shared_mask(id, Some((mask, inverted)));
                };
                pane.child(
                    Self::segmented()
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
                        ))
                        .child(Self::act("Edit mask", "mask-edit", false, cx, move |this| {
                            this.selected = Row::Mask(mask)
                        })),
                )
            })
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
                    channel_label(&channel),
                    ("mask-input", index),
                    on,
                    cx,
                    move |this| {
                        let mut inputs = chosen.clone();
                        if on && inputs.len() > 1 {
                            inputs.retain(|input| *input != channel);
                        } else if !on {
                            // A mask follows two inputs at most: a third
                            // takes the place of the one chosen first.
                            if inputs.len() >= 2 {
                                inputs.remove(0);
                            }
                            inputs.push(channel.clone());
                        }
                        if let Some(mask) = this.document.mask_mut(id) {
                            mask.name = SharedMask::name_for(&inputs);
                            mask.inputs = inputs;
                            // A mask a person changed is theirs: a palette
                            // no longer remakes it.
                            mask.slots.clear();
                        }
                    },
                )
            })
            .collect::<Vec<_>>();
        let shape = mask.shape;
        let reach = mask.reach;
        let touch_ups = mask.touch_ups.len();
        let smoothing = mask.smoothing;
        let removes = self.brush_removes;
        let set_shape = move |this: &mut Self, shape| {
            if let Some(mask) = this.document.mask_mut(id) {
                mask.shape = shape;
            }
        };
        column()
            .child(Self::title(
                format!("Mask: {}", mask.name),
                "Computed from inputs at each pixel, smoothed, then touched up by hand. In the mask, white is where a layer behind it shows.",
            ))
            .child(Self::heading("View"))
            .child(
                Self::segmented()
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
                    )),
            )
            .children(Self::help(
                "The Selected row and final picture layout shows the mask and the final picture side by side.",
            ))
            .child(Self::heading("Used by"))
            .child(div().text_xs().child(if users.is_empty() {
                "None.".to_string()
            } else {
                users.join(", ")
            }))
            .child(Self::heading("Inputs"))
            .child(wrap().children(inputs))
            .children(Self::help(
                "Each input is read as its own Stretch step leaves it, so the mask follows the inputs.",
            ))
            .child(Self::heading("Shape"))
            .child(
                Self::segmented()
                    .child(Self::act(
                        "Lift faint",
                        "mask-lift",
                        shape == MaskShape::PowerOfInverse,
                        cx,
                        move |this| set_shape(this, MaskShape::PowerOfInverse),
                    ))
                    .child(Self::act(
                        "As stretched",
                        "mask-plain",
                        shape == MaskShape::Value,
                        cx,
                        move |this| set_shape(this, MaskShape::Value),
                    )),
            )
            .child(self.labelled_slider(
                format!("Reach {reach:.2}"),
                SliderId::Reach,
                (reach.log2() + 2.0) / 4.0,
                cx,
            ))
            .children(Self::help(
                "Below 1 the mask reaches further into faint signal. Above 1 it keeps to strong signal.",
            ))
            .child(self.labelled_slider(
                format!("Smoothing {smoothing:.1} px"),
                SliderId::Smoothing,
                smoothing / 32.0,
                cx,
            ))
            .children(Self::help(
                "Blurs the mask so the inputs' noise does not become speckle in the layers behind it. 0 leaves the mask as computed.",
            ))
            .child(Self::heading("Touch-ups"))
            .child(div().text_xs().child(format!(
                "{}. Paint with the mask brush.",
                super::panes::counted(touch_ups, "stroke")
            )))
            .child(
                Self::segmented()
                    .child(Self::act("Brush adds", "brush-adds", !removes, cx, |this| {
                        this.brush_removes = false
                    }))
                    .child(Self::act(
                        "Brush removes",
                        "brush-removes",
                        removes,
                        cx,
                        |this| this.brush_removes = true,
                    ))
                    .when(touch_ups > 0, |row| {
                        row.child(Self::act(
                            "Clear touch-ups",
                            "mask-clear",
                            false,
                            cx,
                            move |this| {
                                if let Some(mask) = this.document.mask_mut(id) {
                                    mask.touch_ups.clear();
                                }
                            },
                        ))
                    }),
            )
            .child(Self::act("Remove mask", "mask-remove", false, cx, move |this| {
                this.document.remove_mask(id);
                this.selected = Row::Combined;
            }))
            .children(Self::help(
                "Removing the mask leaves the layers behind it showing everywhere.",
            ))
            .into_any_element()
    }

    /// The tone of every layer that shows an input, in one list: a palette
    /// is a starting point, and each layer's hue and saturation are set
    /// here without selecting the layers one by one.
    fn tones_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut block = column().children(Self::help(
            "Each layer's hue and saturation. A palette sets them to start with.",
        ));
        // Top layer first, as the tree lists them.
        for (index, layer) in self.document.layers().iter().enumerate().rev() {
            let Some(color) = layer.color.filter(|_| layer.source.shows_pixels()) else {
                continue;
            };
            if layer.blend == BlendMode::Luminance {
                continue;
            }
            let (hue, saturation, _) = hue_of(color);
            // A gray shows the hue last set for it.
            let hue = if saturation > 0.0 {
                hue
            } else {
                self.gray_hues.get(&layer.id).copied().unwrap_or(hue)
            };
            block = block
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .pt_1()
                        .child(
                            div()
                                .flex_none()
                                .w(px(14.0))
                                .h(px(14.0))
                                .rounded_sm()
                                .bg(super::panes::swatch(color, 1.0)),
                        )
                        .child(div().flex_1().text_xs().child(layer.name.clone()))
                        .child(Self::note(format!(
                            "{hue:.0}° · {:.0}%",
                            saturation * 100.0
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Self::note("Hue"))
                        .child(self.slider(SliderId::ToneHue(index), hue / 360.0, cx))
                        .child(Self::note("Saturation"))
                        .child(self.slider(SliderId::ToneSaturation(index), saturation, cx)),
                );
        }
        block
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
                            *low,
                            cx,
                        )
                            .children(self.pick_in_row(SliderId::RangeLow, 100, cx)),
                    )
                    .child(
                        self.labelled_slider(to, SliderId::RangeHigh, high.min(1.0), cx)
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
            }
            None => column().child(Self::act(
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
            )),
            Some(_) => column(),
        }
    }

    fn mask_block(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> gpui::Div {
        let id = layer.id;
        column()
            .child(Self::heading("Mask"))
            .child(
                div()
                    .text_xs()
                    .child(mask_words(&self.document, &layer.mask).unwrap_or_else(|| {
                        "None: it applies everywhere. Paint one with the mask brush.".to_string()
                    })),
            )
            .child(self.range_block(&layer.mask, cx))
            .when(layer.mask.is_some(), |pane| {
                pane.child(Self::act(
                    "Remove mask",
                    "layer-unmask",
                    false,
                    cx,
                    move |this| {
                        if let Some(layer) = this.document.layer_mut(id) {
                            layer.mask = None;
                        }
                    },
                ))
            })
    }

    /// Where an adjustment or a tool applies, as a row of choices
    /// ([`Self::scope_choices`]). A click moves it there and selects it.
    /// `None` for a step with no choice to make.
    fn applies_to_block(&self, step: Uuid, cx: &mut Context<Self>) -> Option<gpui::Div> {
        self.scope_block(step, None, cx)
    }

    /// Where a step of the inputs applies, listed under `channel`, as a row
    /// of choices ([`Self::scope_choices`]). `None` for a step with no
    /// choice to make.
    fn input_applies_to_block(
        &self,
        step: Uuid,
        channel: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        self.scope_block(step, Some(channel), cx)
    }

    fn scope_block(
        &self,
        step: Uuid,
        channel: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let choices = self.scope_choices(step, channel)?;
        let help = choices.help;
        let row = choices.choices.into_iter().fold(wrap(), |row, choice| {
            let on = choice.on;
            row.child(Self::act(choice.label, choice.id, on, cx, move |this| {
                this.choose_scope(step, &choice.scope);
            }))
        });
        Some(
            column()
                .child(Self::heading("Applies to"))
                .child(row)
                .children(Self::help(help)),
        )
    }

    fn inspect_adjustment_layer(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> AnyElement {
        self.inspect_step(StepAt::Holder(layer), cx)
    }

    /// An adjustment layer that changes the layers beneath it as a Finish
    /// step changes the picture: a stretch, Tone, a heal or a tool.
    fn inspect_step_layer(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> AnyElement {
        self.inspect_step(StepAt::Holder(layer), cx)
    }

    fn inspect_layer_step(&self, layer: Uuid, id: Uuid, cx: &mut Context<Self>) -> AnyElement {
        self.inspect_step(StepAt::Own { layer, id }, cx)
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

    fn tools_table(&self, cx: &mut Context<Self>) -> gpui::Div {
        let due = self.inputs_to_run();
        let rows = self
            .document
            .channels()
            .into_iter()
            .enumerate()
            .map(|(index, channel)| {
                let words = self.tool_words(&channel);
                let flag = if due.contains(&channel) {
                    " · to run"
                } else {
                    ""
                };
                let picked = channel.clone();
                div()
                    .id(("tools-table", index))
                    .flex()
                    .gap_2()
                    .text_xs()
                    .cursor_pointer()
                    .child(div().w(px(72.0)).child(channel_label(&channel)))
                    .child(div().flex_1().child(format!("{words}{flag}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Row::Input(picked.clone());
                        this.refresh_canvas();
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        column()
            .child(Self::heading("Tools by input"))
            .when_some(self.document.recipe.clone(), |pane, recipe| {
                pane.child(div().text_xs().child(format!("Made with the recipe {recipe}.")))
            })
            .children(rows)
            .children(Self::help(
                "Each input's processing tools, in the order they run. Click an input to change them.",
            ))
    }

    fn inspect_combined(&self, cx: &mut Context<Self>) -> AnyElement {
        column()
            .child(Self::title(
                "Combined",
                "Every layer, blended bottom to top.",
            ))
            .child(self.tools_table(cx))
            .child(self.palette_block(None, cx))
            .child(self.section("tones", "Tones", false, cx, |this, cx| this.tones_block(cx)))
            .child(Self::act("Balance colors", "balance", false, cx, |this| {
                let mut layers = this.document.layers().to_vec();
                balance_colors(&mut layers);
                for balanced in layers {
                    if let Some(layer) = this.document.layer_mut(balanced.id) {
                        layer.color = balanced.color;
                    }
                }
            }))
            .children(Self::help(
                "Scales the added layers together so their sum is full scale.",
            ))
            .into_any_element()
    }

    fn inspect_finish(&self, id: Uuid, cx: &mut Context<Self>) -> AnyElement {
        self.inspect_step(StepAt::Picture(id), cx)
    }

    /// The inspector for a step, wherever the document keeps it: a step of
    /// the inputs, an adjustment layer, a layer's own step, or a step of
    /// the whole picture. Every one shows the same blocks in the same
    /// order: what it is and what it applies to, its controls, its tool's
    /// state, **Applies to**, its mask, and last the row's own block:
    /// its order and what can be done with it, **Remove** at the end
    /// ([`Self::row_block`]).
    fn inspect_step(&self, at: StepAt, cx: &mut Context<Self>) -> AnyElement {
        let found = match &at {
            StepAt::Input { id, .. } | StepAt::Own { id, .. } | StepAt::Picture(id) => {
                self.document.step(*id)
            }
            StepAt::Holder(layer) => layer
                .source
                .adjustment_step()
                .and_then(|step| self.document.step(step.id)),
        };
        let Some((stage, step)) = found else {
            return Self::note("This step is gone.").into_any_element();
        };
        let id = step.id;
        let name = step.kind.name().to_string();
        let tool = crate::studio_model::is_tool_step(step);
        let heal = matches!(step.kind, StepKind::Heal { .. });
        let owner = match &at {
            StepAt::Own { layer, .. } => self.layer(*layer),
            _ => None,
        };
        // What it is, and what it applies to.
        let (title, words) = match &at {
            StepAt::Input { channel, .. } => {
                (name.clone(), self.input_step_words(stage, step, channel))
            }
            StepAt::Holder(layer) => (
                layer.name.clone(),
                if tool {
                    "A tool run on the picture as the layers beneath it make it. Its result covers them.".to_string()
                } else if self.selected_step_layer().is_some() {
                    "A step on the picture as the layers beneath it make it.".to_string()
                } else {
                    "An adjustment of every layer beneath it.".to_string()
                },
            ),
            StepAt::Own { .. } => (
                name.clone(),
                format!(
                    "An edit of {} only.",
                    owner.map_or("its layer", |owner| owner.name.as_str())
                ),
            ),
            StepAt::Picture(_) => (
                name.clone(),
                "A step on the whole picture, after the layers are combined.".to_string(),
            ),
        };
        // Its controls. An adjustment layer shows while it is visible, at
        // its layer's opacity, which are what a step's own switch and
        // opacity are elsewhere; its mask has a block of its own.
        let controls: Vec<AnyElement> = match &at {
            StepAt::Holder(layer) if self.selected_step_layer().is_some() => {
                let mut shown = step.clone();
                shown.enabled = layer.visible;
                shown.opacity = layer.opacity;
                shown.mask = None;
                vec![self
                    .step_controls(StageKind::Finish, &shown, cx)
                    .into_any_element()]
            }
            StepAt::Holder(layer) => {
                let slider = match &step.kind {
                    StepKind::Operation {
                        operation,
                        settings,
                        ..
                    } => amount_range(operation).map(|(low, high)| {
                        self.value_slider(
                            operation.to_string(),
                            amount_in(operation, settings),
                            low,
                            high,
                            false,
                            SliderId::LayerAmount,
                            301,
                            cx,
                        )
                        .into_any_element()
                    }),
                    StepKind::Heal { .. } => None,
                };
                slider
                    .into_iter()
                    .chain([self
                        .labelled_slider(
                            format!("{} {:.0}%", opacity_label(), layer.opacity * 100.0),
                            SliderId::Opacity,
                            layer.opacity,
                            cx,
                        )
                        .into_any_element()])
                    .collect()
            }
            _ => vec![self.step_controls(stage, step, cx).into_any_element()],
        };
        // A tool's settings and whether it has run.
        let tool_block = tool.then(|| match &at {
            StepAt::Input { channel, .. } => self.tools_block(channel, cx),
            StepAt::Holder(layer) => self.late_tool_block(
                step,
                if layer.group.is_some() {
                    "its group's members beneath it"
                } else {
                    "the layers beneath it"
                },
                cx,
            ),
            StepAt::Own { .. } => self.late_tool_block(
                step,
                &format!(
                    "{} alone",
                    owner.map_or("its layer", |owner| owner.name.as_str())
                ),
                cx,
            ),
            StepAt::Picture(_) => self.late_tool_block(step, "the picture", cx),
        });
        let combined = match &at {
            StepAt::Input { .. } => self.combined_block(stage, step, cx),
            _ => None,
        };
        let applies_to = match &at {
            StepAt::Input { channel, .. } => self.input_applies_to_block(id, channel, cx),
            _ if heal => None,
            _ => self.applies_to_block(id, cx),
        };
        // Its mask. An adjustment layer's is its layer's, with a block; any
        // other step's is painted with the mask brush.
        let mask: Vec<AnyElement> = match &at {
            StepAt::Holder(layer) if !heal => vec![
                self.mask_block(layer, cx).into_any_element(),
                self.shared_mask_block(layer, cx).into_any_element(),
            ],
            StepAt::Holder(_) => Vec::new(),
            _ if heal || (tool && matches!(at, StepAt::Picture(_))) => Vec::new(),
            StepAt::Input { .. } if !self.can_mask() => Vec::new(),
            _ => Self::help("Paint with the mask brush to limit where this applies.")
                .map(IntoElement::into_any_element)
                .into_iter()
                .collect(),
        };
        let (order, order_help) = match &at {
            StepAt::Input { channel, .. } => {
                (self.linear_order_block(step, channel, cx), STEP_ORDER_HELP)
            }
            StepAt::Holder(layer) => (Some(self.order_block(layer.id, cx)), LAYER_ORDER_HELP),
            StepAt::Own { .. } | StepAt::Picture(_) => (None, ""),
        };
        // What only a step of the inputs has: a background extraction's
        // method and protected regions, and, among the row's actions,
        // settings of its own in place of the ones every input shares.
        let mut extras: Vec<AnyElement> = Vec::new();
        let mut actions: Vec<AnyElement> = Vec::new();
        if let StepAt::Input { channel, .. } = &at {
            if name == flow_operations::BACKGROUND {
                extras.push(self.background_method_block(id, cx).into_any_element());
                extras.push(self.protect_block(id, cx).into_any_element());
            }
            let adds = crate::studio_model::is_input_adjustment(stage, step);
            if step.band.is_none() && !heal && !adds {
                let channel = channel.to_string();
                actions.push(
                    Self::act(
                        "Own settings".to_string(),
                        "own-settings",
                        false,
                        cx,
                        move |this| {
                            if let Some(own) =
                                own_step_for_channel(&mut this.document, id, &channel)
                            {
                                this.selected = Row::InputStep {
                                    channel: channel.clone(),
                                    step: own,
                                };
                            }
                        },
                    )
                    .into_any_element(),
                );
            }
        }
        // Removing it, and the row selected afterwards.
        let (remove_label, remove_id, holder, after) = match &at {
            StepAt::Input { channel, .. } => (
                if step.band.is_none() {
                    "Remove from every input"
                } else {
                    "Remove"
                },
                "step-remove",
                None,
                Row::Input(channel.to_string()),
            ),
            StepAt::Holder(layer) => ("Remove", "layer-remove", Some(layer.id), Row::Combined),
            StepAt::Own { layer, .. } => ("Remove", "step-remove", None, Row::Layer(*layer)),
            StepAt::Picture(_) => ("Remove", "step-remove", None, Row::Combined),
        };
        let remove = Self::act(remove_label, remove_id, false, cx, move |this| {
            match holder {
                Some(layer) => {
                    this.document.remove_layer(layer);
                }
                None => {
                    this.document.remove_step(id);
                }
            }
            this.selected = after.clone();
        });
        column()
            .child(Self::title(title, words))
            .children(controls)
            .children(tool_block)
            .children(applies_to)
            .children(combined)
            .children(mask)
            .children(extras)
            .child(Self::row_block(
                if matches!(at, StepAt::Holder(_)) {
                    "Layer"
                } else {
                    "Step"
                },
                order,
                actions
                    .into_iter()
                    .chain([remove.into_any_element()])
                    .collect(),
                order_help,
            ))
            .into_any_element()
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
                    Self::segmented()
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

    /// For an adjustment of a group of inputs: whether it changes each
    /// input on its own or works on them combined, where one group of
    /// layers shows them all. `None` for any other step.
    fn combined_block(
        &self,
        stage: StageKind,
        step: &StepRecord,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let band = step.band.as_deref()?;
        if !crate::studio_model::is_input_group(band)
            || !crate::studio_model::is_input_adjustment(stage, step)
        {
            return None;
        }
        let (id, combined) = (step.id, step.combined);
        // The group of layers that shows all of these inputs, if any.
        let layers = self.document.layers().iter().find(|layer| {
            layer.source == LayerSource::Group
                && self.document.inputs_shown_together(layer.id).as_deref() == Some(band)
        });
        let help = match (combined, layers) {
            (false, _) => "Each input is changed on its own, after its stretch. Combined works on the inputs as one image, so a color step such as Saturation or White balance works on the picture's color.".to_string(),
            (true, Some(layers)) => format!(
                "The step works on these inputs combined in {}, where their layers are blended. Anywhere else, such as in one input's own pane, it changes each input on its own.",
                layers.name
            ),
            (true, None) => "No group of layers shows all of these inputs and nothing else, so the step changes each input on its own for now. Put their layers in one group, with no other layers, to combine them.".to_string(),
        };
        Some(
            column()
                .child(Self::field(
                    "Works on",
                    Self::segmented()
                        .child(Self::act(
                            "Each input",
                            "inputs-each",
                            !combined,
                            cx,
                            move |this| {
                                this.document.set_step_combined(id, false);
                            },
                        ))
                        .child(Self::act(
                            "Combined",
                            "inputs-combined",
                            combined,
                            cx,
                            move |this| {
                                this.document.set_step_combined(id, true);
                            },
                        )),
                ))
                .children(Self::help(help)),
        )
    }

    /// What a step of the inputs applies to, in a sentence, for the step
    /// as listed under `channel`.
    fn input_step_words(&self, stage: StageKind, step: &StepRecord, channel: &str) -> String {
        let shared = step.band.is_none();
        // An adjustment for every input adds to each input's own; other
        // steps for every input give way to an input's own of their kind.
        let adds = crate::studio_model::is_input_adjustment(stage, step);
        if let Some(group) = crate::studio_model::group_applies_to(&self.document, step) {
            if crate::studio_model::is_tool_step(step) {
                format!(
                    "Applies to {group}: their registered inputs combined into one color image."
                )
            } else {
                if step.combined {
                    format!("Applies to {group}.")
                } else {
                    format!("Applies to {group}, each after its stretch.")
                }
            }
        } else if shared && adds {
            "Applies to every input of stacks, after each one's stretch.".to_string()
        } else if shared {
            "Applies to every input that has no step of its own of this kind.".to_string()
        } else {
            format!("Applies to {} only.", channel_label(channel))
        }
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
            .child(Self::note(if above > 0.0 {
                format!(
                    "Clipped: {black:.2}% to black, {white:.2}% to white. Above SDR white: {above:.2}%"
                )
            } else {
                format!("Clipped: {black:.2}% to black, {white:.2}% to white")
            }))
            .children(Self::help(
                "A logarithmic scale draws each bar by the logarithm of its count, so the few bright pixels of a mostly dark picture show beside the sky. Hold the pointer over the chart for a larger one.",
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
        block.children(Self::help(
            "With HDR on, the whole picture may be brighter than SDR white, up to the headroom (each stop doubles the light): the stretches, the combined picture and every Finish step. Every stretch continues above its knee into the headroom, so the band's brightest sample reaches the top; Layered, HDR also compresses the core. A lower knee gives the bright core more of the headroom and more contrast there. Every view of the picture shows it brighter than white on an HDR display. Export it as AVIF, a 32-bit float TIFF, FITS or XISF to keep it.",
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
                "Export",
                match running {
                    Some(run) => Self::act("Stop export", "export-stop", false, cx, move |_| {
                        run.stop()
                    }),
                    None => Self::button("Export…", "export", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.open_menu = None;
                            this.pick_export_of(place.clone(), cx);
                            cx.stop_propagation();
                            cx.notify();
                        },
                    )),
                },
            ))
            .child(Self::field(
                "Format",
                gpui::div().flex().flex_wrap().children(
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
            .when(self.export_format() == "tif", |block| {
                block.child(Self::field(
                    "TIFF",
                    gpui::div()
                        .flex()
                        .child(Self::act("16-bit", "tiff-16", !self.tiff_float, cx, |this| {
                            this.tiff_float = false
                        }))
                        .child(Self::act("32-bit float", "tiff-32", self.tiff_float, cx, |this| {
                            this.tiff_float = true
                        })),
                ))
            })
            .when(
                self.export_format() == "jpg" && self.document.headroom.is_some(),
                |block| {
                    let sdr_only = self.jpeg_sdr_only;
                    block.child(Self::field(
                        "JPEG",
                        gpui::div()
                            .flex()
                            .child(Self::act(
                                "With a gain map",
                                "jpeg-gain-map",
                                !sdr_only,
                                cx,
                                |this| this.jpeg_sdr_only = false,
                            ))
                            .child(Self::act("SDR only", "jpeg-sdr", sdr_only, cx, |this| {
                                this.jpeg_sdr_only = true
                            })),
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
            .when(!self.export_line.is_empty(), |block| {
                block.child(Self::note(self.export_line.clone()))
            })
            .children(Self::help(
                "Saves the picture as the canvas shows it, cropped, at full resolution: TIFF at 16 bits per channel or as 32-bit floats, PNG at 16 bits, JPEG at 8 bits, FITS or XISF as 32-bit floats, or AVIF as HDR (PQ, Rec. 2020), which keeps an HDR picture's brightest areas above SDR white. A JPEG of an HDR picture holds an SDR rendition, which any program shows, and with a gain map an HDR display shows the brightest areas above SDR white too; SDR only leaves the gain map out. The SDR rendition is the picture as it is up to four fifths of SDR white, with what is brighter compressed beneath white. Format sets the file's extension; an HDR picture starts as AVIF. A 32-bit float TIFF also keeps values above SDR white as they are. An extension typed in the name wins. A TIFF carries the working space's color profile. A PNG or a JPEG is written in the color space chosen in Settings, under Export, with its profile: Display P3 unless you change it. For a picture on a PSF Guard server, Also save to the project uploads the file to the project as well, with the document revision it came from.",
            ))
    }

    fn inspect_final(&self, cx: &mut Context<Self>) -> AnyElement {
        column()
            .child(Self::title("Final picture", "Every step of the document."))
            .child(self.hdr_block(cx))
            .child(self.export_block(cx))
            .child(self.crop_block(cx))
            .child(self.editor_block(crate::studio_model::Place::Final, cx))
            .child(self.workspace_block(cx))
            .into_any_element()
    }

    /// What the picture keeps: the automatic crop, the whole image, or the
    /// frame committed with the Crop tool.
    fn crop_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let crop = self.document.crop;
        let drawn = matches!(crop, CropRecord::Region { .. });
        column()
            .child(Self::field(
                "Crop",
                Self::segmented()
                    .child(Self::act(
                        "Auto",
                        "crop-auto",
                        crop == CropRecord::Automatic,
                        cx,
                        |this| {
                            this.document.crop = CropRecord::Automatic;
                            this.refresh_canvas();
                            this.canvas.edit(|canvas| canvas.fit());
                        },
                    ))
                    .child(Self::act(
                        "Whole",
                        "crop-whole",
                        crop == CropRecord::Whole,
                        cx,
                        |this| {
                            this.document.crop = CropRecord::Whole;
                            this.refresh_canvas();
                            this.canvas.edit(|canvas| canvas.fit());
                        },
                    ))
                    .child(Self::act("Drawn", "crop-drawn", drawn, cx, |this| {
                        this.tool = Tool::Crop;
                    })),
            ))
            .when_some(
                match crop {
                    CropRecord::Region { width, height, .. } => Some((width, height)),
                    _ => self
                        .band_info
                        .automatic_crop
                        .filter(|_| crop == CropRecord::Automatic)
                        .map(|[_, _, width, height]| (width, height)),
                },
                |block, (width, height)| block.child(Self::note(format!("{width} × {height} pixels"))),
            )
            .children(Self::help(
                "Auto crops to the largest rectangle every input covers, removing the empty edges left by registration. Drawn takes the Crop tool in hand: set its frame, which can be rotated, and commit it.",
            ))
    }

    // ---- blocks under the row's controls --------------------------------

    /// The zoom and the pyramid level the view reads. Every step's result
    /// is drawn at any zoom: the tools ran on the whole stack when the store
    /// was prepared.
    fn zoom_notes(&self, _channel: &str) -> gpui::Div {
        let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
        let level = level_for_zoom(zoom, self.levels);
        column().child(Self::heading("Zoom")).child(
            div()
                .text_xs()
                .child(format!("Zoom {:.0}%, pyramid level {level}", zoom * 100.0)),
        )
    }

    /// The round trip to another editor for the picture at `place`: the
    /// button that writes it to a file, adds a layer that shows the file,
    /// and opens the file in its default app.
    fn editor_block(&self, place: crate::studio_model::Place, cx: &mut Context<Self>) -> gpui::Div {
        column()
            .child(Self::heading("External editor"))
            .child(Self::act(
                "Open in external editor",
                "editor-open",
                false,
                cx,
                move |this| {
                    if let Err(reason) = this.open_in_editor(place.clone(), true) {
                        this.tell_export(&reason);
                    }
                },
            ))
            .children(Self::help(
                "Writes this picture as a 16-bit TIFF beside the document, adds a layer on top of every layer that shows the file, and opens the file in its default app, such as Photoshop. Save it there and the layer shows the edit. The file is the whole frame, without the crop, so the layer lines up with the picture. Hide or remove the layer to go back to Studio's picture.",
            ))
    }

    /// A picture as one file: the buttons that write the open picture's
    /// workspace and open one as a new picture.
    fn workspace_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        // While a workspace is written or read, the one button stops it.
        if let Some(task) = self.workspace_task() {
            return column()
                .child(Self::heading("Workspace"))
                .child(Self::note(task.describe()))
                .child(Self::act("Stop", "workspace-stop", false, cx, |this| {
                    this.stop_workspace()
                }));
        }
        column()
            .child(Self::heading("Workspace"))
            .child(
                wrap()
                    .child(
                        Self::button("Export workspace…", "workspace-export", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.open_menu = None;
                                this.pick_export_workspace(cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        Self::button("Import workspace…", "workspace-import", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.open_menu = None;
                                this.pick_import_workspace(cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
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
        column()
            .child(Self::title(
                layer.name.clone(),
                "A layer that shows an image file.",
            ))
            .child(self.shows_block(
                "Only shows this layer's file, without its opacity or blend, and without the layers beneath.",
                cx,
            ))
            .child(Self::heading("File"))
            .child(Self::note(file.name.clone()))
            .children(follows.map(Self::note))
            .children(self.file_layer_state(id).map(Self::note))
            .child(Self::act(
                "Open in external editor",
                "layer-editor-open",
                false,
                cx,
                move |this| {
                    if let Err(reason) = this.open_layer_in_editor(id, true) {
                        this.say(&reason);
                    }
                },
            ))
            .children(Self::help(
                "The picture keeps its own copy of the file. While the file it was added from is still there, the layer follows it: save the file in another app and the layer shows the new content. Open in external editor opens that file in its default app. The file's values are read as display values in the picture's working space; a color profile in the file is not read.",
            ))
            .child(self.labelled_slider(
                format!("{} {:.0}%", opacity_label(), layer.opacity * 100.0),
                SliderId::Opacity,
                layer.opacity,
                cx,
            ))
            .child(self.blend_block(layer, cx))
            .child(self.mask_block(layer, cx))
            .child(self.shared_mask_block(layer, cx))
            .child(Self::divider())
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
            .child(Self::row_block(
                "Layer",
                Some(self.order_block(id, cx)),
                vec![Self::act("Remove", "layer-remove", false, cx, move |this| {
                    this.document.remove_layer(id);
                    this.selected = Row::Combined;
                })
                .into_any_element()],
                LAYER_ORDER_HELP,
            ))
            .into_any_element()
    }

    /// Where a heal stroke goes, for the selected row.
    pub(super) fn heal_target(&self) -> String {
        match &self.selected {
            Row::Input(channel)
            | Row::InputStack(channel)
            | Row::InputStep { channel, .. }
            | Row::InputGroup { first: channel, .. } => {
                format!("the {} input only", channel_label(channel))
            }
            Row::Layer(layer) | Row::LayerStep { layer, .. } | Row::LayerMask(layer) => {
                match self.layer(*layer) {
                    Some(layer) if layer.source.shows_pixels() => {
                        format!("the layer {} only", layer.name)
                    }
                    Some(layer) if layer.source.is_adjustment() => format!(
                        "the picture as {} leaves it, as a Heal layer right above it",
                        layer.name
                    ),
                    _ => "nothing: a group has no pixels to heal".to_string(),
                }
            }
            Row::Combined | Row::Finish(_) | Row::Final | Row::Mask(_) => {
                "the whole picture".to_string()
            }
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
            "Matched: the copy takes the brightness and color around the stroke, all along it."
        } else if is_matched {
            "Matched by one brightness for the whole stroke, as documents saved before this version did. Click Matched to match it along the stroke."
        } else {
            "Exact: the copy is the source as it is."
        };
        Some(
            column()
                .child(Self::field(
                    "Source",
                    Self::segmented()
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
                        Self::segmented()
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
            Row::Combined => self.inspect_combined(cx),
            Row::Finish(step) => self.inspect_finish(step, cx),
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
            .p_3()
            .bg(rgb(PANE))
            // The tool in hand's settings are in the bar above the canvas.
            // The row's painted mask is the row's, so it is here: first
            // while the mask brush is in hand, where a person looks while
            // painting, and after the row's other controls otherwise.
            .children(self.histogram_section(cx))
            .when(brushing, |pane| pane.children(self.painted_mask_block(cx)))
            .when(gradients_first, |pane| {
                pane.children(self.gradient_block(cx))
            })
            .child(controls)
            .when(!brushing, |pane| pane.children(self.painted_mask_block(cx)))
            .when(!gradients_first, |pane| {
                pane.children(self.gradient_block(cx))
            })
            .children(self.export_row_section(cx))
            .child(div().flex_1())
            .child(self.section("readout", "Canvas", false, cx, |this, _| {
                column().children(
                    this.readout()
                        .into_iter()
                        .map(|line| div().text_xs().child(line)),
                )
            }))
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
