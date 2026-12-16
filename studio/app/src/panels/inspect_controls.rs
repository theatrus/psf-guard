//! The controls of a step in the inspector: its sliders and choices, by
//! what the step does.

use super::*;

impl Studio {
    /// The narrowband balance: on or off, and its settings, which the canvas
    /// draws at once. It matches OIII, and SII, to H-alpha, each by a curve
    /// resolved from the stretched channels.
    pub(super) fn balance_block(&self, step: &StepRecord, cx: &mut Context<Self>) -> gpui::Div {
        let id = step.id;
        let StepKind::Operation { settings, .. } = &step.kind else {
            return column();
        };
        let balance = settings["balance"].clone();
        let on = balance.is_object();
        let switch = Self::field(
            "Balance",
            Self::on_off("balance-on", on, cx, move |this, on| {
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
                    crate::studio_model::starting_balance()
                } else {
                    serde_json::Value::Null
                };
                this.document.set_step_settings(id, settings);
            }),
        );
        let sliders = super::super::panes::BALANCE_CONTROLS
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
                    crate::studio::sliders::SliderValue::new(
                        label.to_string(),
                        value,
                        *low,
                        *high,
                        false,
                    ),
                    SliderId::BalanceParam(index),
                    600 + index,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        column()
            .child(switch)
            .children(sliders)
            .children(Self::help(
                "Matches OIII, and SII, to H-alpha: each by a curve worked out from the stretched channels, which the canvas draws once it is resolved. Shadow protection keeps the darkest sky as it is.",
            ))
    }

    /// What every step's controls share: on or off, its amount, whether the
    /// canvas draws it, and its mask.
    pub(super) fn step_controls(
        &self,
        stage: StageKind,
        step: &StepRecord,
        cx: &mut Context<Self>,
    ) -> Panel {
        let id = step.id;
        let enabled = step.enabled;
        let name = step.kind.name().to_string();
        let masked = step.mask.is_some();
        // A heal of one layer applies where its stroke is, so it has an
        // opacity and no mask of its own.
        let own_heal = matches!(step.kind, StepKind::Heal { .. })
            && matches!(self.selected, Row::LayerStep { .. });
        // An adjustment layer's mask is its layer's, in a group of its own.
        let of_layer = self.selected_step_layer().is_some();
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
            } if crate::server::stack_preview::color_steps::is_color_step(operation) => {
                Some(self.color_controls(operation, settings, cx))
            }
            StepKind::Operation {
                operation,
                settings,
                ..
            } if crate::multiscale_step::is_multiscale(operation) => {
                Some(self.multiscale_controls(id, operation, settings, cx))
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
            } if operation == crate::studio_model::step_operations::PIXEL_MATH => {
                Some(self.pixel_math_controls(id, settings, cx))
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
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == flow_operations::LINEAR_FIT => {
                Some(self.linear_fit_controls(id, settings, cx))
            }
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == flow_operations::LINE_SUM => {
                Some(self.line_sum_controls(id, settings, cx))
            }
            StepKind::Operation { operation, .. } => amount_range(operation).map(|(low, high)| {
                let value = amount(step);
                self.value_slider(
                    crate::studio::sliders::SliderValue::new(
                        "Amount".to_string(),
                        value,
                        low,
                        high,
                        false,
                    ),
                    SliderId::Amount,
                    300,
                    cx,
                )
            }),
            StepKind::Heal { .. } => None,
        };
        let heal = self.heal_step_options(step, cx);
        Panel::new()
            .group()
            .child(Self::field("Step", Self::on_off("step-on", enabled, cx, move |this, on| {
                this.document.set_step_enabled(id, on);
            })))
            .children(slider)
            .when(name == flow_operations::STAR_STRETCH, |pane| {
                pane.children(self.star_hdr_sliders(cx))
            })
            .children(heal)
            .when(name == flow_operations::BACKGROUND, |pane| {
                pane.child(self.background_method_block(id, cx))
            })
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
                                    Self::actions().child(Self::open_settings_button("calibration-settings", cx)),
                                )
                            },
                        )
                        // Fainter stars to measure, where Seiza publishes
                        // Gaia DR4 for the picture's part of the sky.
                        .children(self.gaia_dr4_block(cx))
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
                pane.named("Mask")
                    .child(div().text_xs().child(words))
            })
            // An input's tool or deconvolution takes a painted mask, which
            // preparing the picture applies: where it covers, the input
            // keeps its pixels from before the step.
            .when(
                stage == StageKind::Linear && self.input_step_masks(id),
                |pane| {
                    pane.when(step.mask.is_none(), |pane| pane.named("Mask"))
                        .children(Self::help(
                            "Paint with the mask brush where this step should leave the input as it was, such as a small nebula that sharpening would shrink. The mask applies when the picture is prepared: after you finish with the mask brush, the tools run automatically, or when you click Run tools if automatic runs are off. The tool's result is kept, so a mask change does not run it again.",
                        ))
                },
            )
            // A step on layers or on the picture can be limited by
            // brightness; an input's steps are baked into the input.
            .when(
                stage != StageKind::Linear
                    && stage != StageKind::Stretch
                    && !own_heal
                    && !of_layer,
                |pane| {
                    pane.when(step.mask.is_none(), |pane| {
                        pane.named("Mask")
                    })
                    .child(self.range_block(&step.mask, cx))
                },
            )
            .when(masked, |pane| {
                pane.child(Self::actions().child(Self::act(
                    "Remove mask",
                    "step-unmask",
                    false,
                    cx,
                    move |this| {
                        this.document.clear_step_mask(id);
                    },
                )))
            })
    }

    /// The Color calibration step's controls: the filters and sensor the
    /// stars' colors are predicted through, whether H-alpha, OIII and SII
    /// are calibrated too, and whether the sky is made neutral. They are the
    /// controls PSF Guard's web page shows for the step, with its labels.
    /// A change takes effect when the picture is prepared again.
    pub(super) fn calibration_controls(
        &self,
        id: Uuid,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // The step is shared by every input; shown from one, it offers that
        // input's filters: narrowband for a line, LRGB for the others.
        let line_input = match &self.selected {
            Row::InputStep { channel, .. } => {
                let base = channel.stack();
                Some(["ha", "oiii", "sii"].contains(&base))
            }
            _ => None,
        };
        let context = crate::studio_model::ControlContext {
            line_input,
            ..Default::default()
        };
        self.choices_and_switches(
            "calibration",
            flow_operations::COLOR_CALIBRATION,
            id,
            settings,
            context,
            cx,
        )
        .children(Self::help(
            "Selected from an L, R, G or B input, the step shows its LRGB filters: with a set chosen, each star's colors are predicted through the filters and the sensor, from its Gaia spectrum when the Gaia spectra catalog is installed. Selected from an H-alpha, OIII or SII input, it shows the Narrowband filters: choosing them calibrates the lines so that lines of equal flux come out equal, and None leaves the lines as they are. Chroma Sloan takes i′ as red, r′ as green and g′ as blue. The IMX571 is in the ASI2600 and QHY268, the IMX455 in the ASI6200 and QHY600, the IMX585 in the ASI585 and Uranus, the IMX533 in the ASI533 and Saturn, the IMX294 in the ASI294. A change calibrates the picture again when it is prepared: the tools run automatically, or when you click Run tools if automatic runs are off.",
        ))
    }

    /// The Linear fit step's control, **Fit to**: which input of the
    /// step's group the others are brought to the levels of. A change
    /// takes effect when the picture is prepared again.
    pub(super) fn linear_fit_controls(
        &self,
        id: Uuid,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let context = self.document.control_context(id);
        self.choices_and_switches(
            "linear-fit",
            flow_operations::LINEAR_FIT,
            id,
            settings,
            context,
            cx,
        )
        .children(Self::help(
            "A Linear fit brings the inputs of a group to one level while they are still linear, so that stretching them together keeps their balance. Each input is multiplied and shifted until it matches the input you choose in Fit to, which stays as it is. Fit to the strongest line, usually Ha. A fit adds no signal: a faint input brought up to a bright one brings its noise up with it. A change fits the inputs again when the picture is prepared: the tools run automatically, or when you click Run tools if automatic runs are off.",
        ))
    }

    /// The Weighted sum step's controls: **Weights**, and while they are set by
    /// hand, a weight for each input the sum adds. A change takes effect
    /// when the picture is prepared again.
    pub(super) fn line_sum_controls(
        &self,
        id: Uuid,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use psf_studio_core::line_sum;
        let context = self.document.control_context(id);
        let sum = self
            .document
            .step(id)
            .and_then(|(_, step)| step.band.clone())
            .unwrap_or_default();
        let mut block = self.choices_and_switches(
            "line-sum",
            flow_operations::LINE_SUM,
            id,
            settings,
            context,
            cx,
        );
        if line_sum::is_manual(settings) {
            // Only the inputs this sum adds: a weight for another is not
            // read.
            let lines = crate::studio_model::sum_inputs(&sum, &self.document.channels())
                .unwrap_or_default();
            for (index, (line, _)) in line_sum::inputs().enumerate() {
                let Some(input) = lines.iter().find(|input| input.role_and_number().0 == line)
                else {
                    continue;
                };
                let weight = line_sum::manual_weight(settings, line);
                block = block.child(self.labelled_slider(
                    format!("{} {weight:.2}", self.document.input_label(input)),
                    SliderId::LineSumWeight(index),
                    weight.clamp(0.0, 1.0) as f32,
                    cx,
                ));
            }
        }
        // The weights the sum in the store was made with, which are the
        // measured ones while Weights is Measured.
        block = block.child(Self::note(match self.line_sum_as_made(&sum) {
            Some(made) if !self.inputs_to_run().contains(&sum) => format!("Made with {made}."),
            Some(made) => format!("Made with {made}. It is made again when the tools run."),
            None => "Not made yet. It is made when the tools run.".to_string(),
        }));
        let weights = "Set by hand lets you choose: the weights are shares, so 0.5 and 0.5 count the same as 1 and 1, and 0 leaves an input out. The sum is made from each input after its own steps, so remove the stars from every input or from none. A change makes the sum again when the picture is prepared: the tools run automatically, or when you click Run tools if automatic runs are off.";
        let made = match line_sum::Kind::of(sum.role_and_number().0) {
            Some(line_sum::Kind::Broadband) => format!(
                "A Weighted sum adds your broadband stacks together while they are still linear, and makes the input named {}. Use it as the picture's luminance: the stacks show the same light, so the sum has less noise than any one of them. Each stack is first matched to the brightness and sky of {}, then added at its weight. Measured gives each stack the weight that leaves the least noise in the sum.",
                self.document.input_label(&sum),
                sum.made_from()
                    .map(|level| self.document.input_label(level))
                    .unwrap_or_default(),
            ),
            _ => "A Weighted sum adds Ha, OIII and SII together while they are still linear, and makes the input named Synthetic luminance. Use it as a luminance: it shows gas that shines through any of the filters, where hydrogen alone leaves oxygen dark. Each input is first brought to hydrogen's brightness, then added at its weight. Measured gives a clean input a large weight and a noisy input a small one.".to_string(),
        };
        block.children(Self::help(format!("{made} {weights}")))
    }

    /// The choices and switches of a step of `operation`, as
    /// [`crate::studio_model::shown_controls`] lists them for `context`.
    /// Each sets its one setting and keeps the rest. `key` begins the
    /// element ids, so two steps' menus stay apart.
    pub(super) fn choices_and_switches(
        &self,
        key: &'static str,
        operation: &'static str,
        id: Uuid,
        settings: &serde_json::Value,
        context: crate::studio_model::ControlContext,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::studio_model::{control_value, set_control, shown_controls, ControlKind};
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
                                (SharedString::from(format!("{key}-{}", control.id)), index),
                                current.as_str() == Some(choice.value.as_str()),
                                cx,
                                setter(serde_json::Value::from(choice.value.clone())),
                            )
                        })
                        .collect();
                    block.child(Self::field(
                        control.label.clone(),
                        self.menu(format!("{key}-{}", control.id), "Choose", picks, cx),
                    ))
                }
                ControlKind::Switch => {
                    let on = current.as_bool() == Some(true);
                    block.child(Self::field(control.label.clone(), {
                        let set = setter(serde_json::Value::Bool(!on));
                        let id = SharedString::from(format!("{key}-{}", control.id));
                        Self::on_off(id, on, cx, move |this, _| set(this))
                    }))
                }
                // A Pixel math step's expressions have their own editor.
                ControlKind::Slider { .. } | ControlKind::Expression => block,
            };
        }
        block
    }

    /// Link with, on an input's first Stretch step: the other inputs, each
    /// a button that is on while its stretch is linked with this one.
    /// `None` for any other step, and for a picture with one input.
    fn stretch_link_block(&self, id: Uuid, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let input = self.document.stretch_link_input(id)?;
        let others = self.document.stretches_to_link(&input);
        if others.is_empty() {
            return None;
        }
        let linked = self.document.stretch_linked_with(&input);
        let buttons = others.into_iter().enumerate().map(|(index, other)| {
            let on = linked.contains(&other);
            let (input, linked) = (input.clone(), linked.clone());
            Self::act(
                self.document.input_label(&other),
                ("stretch-link", index),
                on,
                cx,
                move |this| {
                    if on {
                        this.document.unlink_stretch(&other);
                    } else {
                        // This input first: the others take its stretch.
                        let mut inputs = vec![input.clone()];
                        inputs.extend(linked.iter().cloned());
                        inputs.push(other.clone());
                        this.document.link_stretches(&inputs);
                    }
                },
            )
        });
        Some(
            column()
                .child(Self::field(
                    "Link with",
                    Self::choice_flow().children(buttons),
                ))
                .children(Self::help(
                    "A stretch is worked out from its own input: it puts that input's sky at the Background level, so every input ends with the same sky. Linked stretches are worked out from the linked inputs together, as if they were one image, and share one kind of stretch and its settings. An input that is brighter everywhere, such as hydrogen in a frame it fills, then stays brighter than the others. Red, green and blue that color calibration matched are already stretched together.",
                )),
        )
    }

    /// A Stretch or Output stretch step's controls: which of Seiza's
    /// stretches it is, and that stretch's settings. A step that follows
    /// another Stretch step of the same input stretches what that one left,
    /// as an output stretch stretches what the output stretches before it
    /// left. An output stretch also chooses how it treats the channels.
    pub(super) fn stretch_controls(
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
        block = block.children(self.stretch_link_block(id, cx));
        for index in 0..stretch_settings(&kind).len() {
            let Some((key, label, low, high)) = self.stretch_setting(&kind, index) else {
                continue;
            };
            // The HDR settings are under the HDR heading.
            if super::super::panes::is_hdr_setting(key) {
                continue;
            }
            let value = super::super::panes::stretch_value(&settings["model"], key, low);
            block = block.child(
                self.value_slider(
                    crate::studio::sliders::SliderValue::new(
                        label.to_string(),
                        value,
                        low,
                        high,
                        false,
                    ),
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
            let floor = super::super::panes::sky_floor(settings);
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
                    "Sets stretched sky up to this level to black, and stretches the range above it so that white stays white, as Sky floor does in the layered stretches. Use it to remove what background extraction leaves behind. At 0, the stretch is unchanged.",
                ));
        }
        // Core compression before an input's first stretch, unless that is
        // a layered one, which reads maps of its own (Layered, HDR has its
        // own compression), or a masked one, which holds bright cores back
        // itself. It works on the input as stacked, so a later Stretch
        // step has none.
        let takes_core = crate::studio_model::takes_core_compression(&kind);
        if !output && takes_core && !first {
            block = block.child(Self::note(
                "Core compression is set on this input's first Stretch step: it works on the input before any stretch.",
            ));
        }
        if !output && takes_core && first {
            let core = crate::studio_model::core_compression(settings);
            let (low, high) = super::super::panes::CORE_THRESHOLD;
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
            let own_start = settings["model"][super::super::panes::GHS_HEADROOM_START].is_number();
            block = block.child(Self::heading("HDR"));
            for (index, (key, label, low, high)) in stretch_settings(&kind).iter().enumerate() {
                if !super::super::panes::is_hdr_setting(key) {
                    continue;
                }
                block = block.child(
                    self.value_slider(
                        crate::studio::sliders::SliderValue::new(
                            label.to_string(),
                            super::super::panes::ghs_hdr_value(&settings["model"], key, knee),
                            *low,
                            *high,
                            false,
                        ),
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
                    "This stretch starts using the headroom at its own Headroom from. The picture's Knee does not change that."
                } else {
                    "This stretch starts using the headroom at the picture's Knee until you set Headroom from."
                }))
                .children(Self::help(
                    "Headroom from is a brightness this stretch receives, between its Black point (0) and its White point (1). Up to that brightness the curve is the one the settings above describe. Above it, the curve continues into the picture's headroom with no step or kink, up to the input's brightest sample. A lower start gives a bright core more of the headroom and more contrast there. Headroom amount is how far into the headroom the brightest sample goes: at 1 it reaches the top of the headroom, at 0.5 half of the headroom's stops, and at 0 it ends at white, so nothing in this input is brighter than white.",
                ));
            if own_start {
                let settings = settings.clone();
                block = block.child(Self::actions().child(Self::act(
                    "Use the picture's Knee",
                    "ghs-headroom-start-clear",
                    false,
                    cx,
                    move |this| {
                        let mut settings = settings.clone();
                        if let Some(model) = settings["model"].as_object_mut() {
                            model.remove(super::super::panes::GHS_HEADROOM_START);
                        }
                        this.document.set_step_settings(id, settings);
                    },
                )));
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
        block.child(Self::actions().child(Self::act(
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
                if this.document.insert_step(stage, at + 1, next).is_ok()
                    && let Row::InputStep { channel, .. } = &this.selected
                {
                    this.selected = Row::InputStep {
                        channel: channel.clone(),
                        step: new,
                    };
                }
            },
        )))
        .children(Self::help(if output {
            "Output stretches apply in order to the combined picture. Each is resolved from what the one before it left."
        } else {
            "Stretches of one input apply in order. Each is resolved from what the one before it left."
        }))
    }

    /// A Tone and color step's controls: Camera Raw's Basic sliders.
    pub(super) fn tone_controls(
        &self,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let tone = crate::tone_step::from_settings(settings);
        let values = [
            tone.exposure,
            tone.contrast,
            tone.highlights,
            tone.shadows,
            tone.whites,
            tone.blacks,
            tone.texture,
            tone.texture_scale,
            tone.clarity,
            tone.clarity_scale,
            tone.dehaze,
            tone.vibrance,
            tone.saturation,
        ];
        let mut block = column();
        for (index, ((key, label, low, high), value)) in
            seiza_compose::tone::CONTROLS.iter().zip(values).enumerate()
        {
            // Camera Raw's Presence group: Texture, Clarity and Dehaze, then
            // Vibrance and Saturation.
            if index == 6 {
                block = block.child(Self::heading("Presence"));
            }
            if crate::studio_model::TONE_SCALES.contains(key) {
                block = block.child(self.labelled_slider(
                    format!("{label} {value:.0} px"),
                    SliderId::FinishParam(index),
                    (value - low) / (high - low),
                    cx,
                ));
                continue;
            }
            block = block.child(self.value_slider(
                crate::studio::sliders::SliderValue::new(
                    label.to_string(),
                    value,
                    *low,
                    *high,
                    true,
                ),
                SliderId::FinishParam(index),
                700 + index,
                cx,
            ));
        }
        block.children(Self::help(
            "Exposure, Contrast, Highlights, Shadows, Whites and Blacks change the brightness and keep each pixel's color. Whites up and Blacks down clip more of the picture to white and to black. Highlights and Shadows move the tones of each area and keep the detail in it, so a star stays as bright above a lifted sky. Texture raises or lowers fine detail, and Clarity the contrast of larger structures in the midtones. Texture scale and Clarity scale set how large that detail is, in pixels of the picture: for example, lower Clarity scale for fine dust lanes and raise it for broad clouds. Dehaze takes away a gray veil such as sky glow while keeping colored nebulae. When the picture is HDR (turn on HDR in the top bar or under Final picture), the brightest areas keep their place above SDR white instead of clipping; raise Exposure or Whites to put more there.",
        ))
    }

    /// A Color mixer or Color grading step's controls: three sliders for
    /// each color or tonal range, a section each, and a grading's Blending
    /// and Balance. A color mixer's sections start collapsed, with the
    /// values that are not 0 in each section's title.
    pub(super) fn color_controls(
        &self,
        operation: &str,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::server::stack_preview::color_steps::{controls, GRADING, GRADING_GROUPS, MIXER_GROUPS};
        let grading = operation == GRADING;
        let all = controls(operation);
        let values: Vec<f32> = all.iter().map(|control| control.value(settings)).collect();
        let groups: &[crate::server::stack_preview::color_steps::Group] = if grading {
            &GRADING_GROUPS
        } else {
            &MIXER_GROUPS
        };
        let mut block = column();
        for (at, group) in groups.iter().enumerate() {
            let first = at * 3;
            let own: Vec<(usize, crate::server::stack_preview::color_steps::Control, f32)> = (first..first + 3)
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

    /// A White balance, an Unsharp mask, a Glow or a Compress highlights
    /// step's controls: a slider each.
    pub(super) fn detail_controls(
        &self,
        operation: &str,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::detail_steps::{
            controls, COLOR_NOISE, COMPRESS_HIGHLIGHTS, GLOW, LOCAL_EQUALIZATION, WHITE_BALANCE,
        };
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
        } else if operation == COMPRESS_HIGHLIGHTS {
            "Brings everything brighter than the knee under Compress to, and leaves the rest of the picture as it is. Compress to is a brightness of the picture: 1.00 is SDR white, and an HDR picture goes above it. Knee is where the compression starts, as a share of Compress to: at 0.80 it starts at four fifths of that brightness. A lower knee compresses more of the picture and keeps more contrast in what is compressed. Each pixel keeps its color. Use it for a bright range that the stretch's HDR controls do not bring down, and add a mask by brightness to limit it further."
        } else if operation == COLOR_NOISE {
            "Takes colored speckle out of the sky and keeps the picture's grain. Each pixel takes the color of the pixels around it and keeps its own brightness. Amount is how much of the color is replaced. Radius is how far around each pixel it looks, in pixels of the picture: raise it for larger blotches of color. Protect above keeps the color of everything brighter than it, so raise it to include brighter parts. Stars keep their own color."
        } else if operation == LOCAL_EQUALIZATION {
            "Brings out detail in a part of the picture that looks flat, such as a bright core or a dust lane. It raises the contrast inside a square around each pixel and keeps that square's brightness. Amount is how much of the change is made. Contrast limit is the most that contrast may rise: 2 doubles it at most. Radius is half the width of the square, in pixels of the picture. It raises noise in the sky as well, so add a mask that covers only the part you want."
        } else if operation == GLOW {
            "Adds a soft light around the bright parts of the picture. PSF Studio blurs a copy of the bright parts and adds it back as light, so bright nebula gains a halo and the faint parts beside it get brighter. Amount is how much light is added; 0 changes nothing, so raise it to see the glow. Radius is how far the light spreads, in pixels of the picture. Black point sets how bright a part must be to glow: nothing darker than it adds light, so raise it until the sky stays dark. Stars glow too. To leave them out, put the step on a part without stars, such as Nebula: choose the part under Applies to."
        } else {
            "Sharpens the picture's brightness and keeps each pixel's color. Amount is how much detail is added: 1 adds it once, and 0 changes nothing. Radius is the size of the detail, in pixels of the picture. Threshold leaves differences smaller than it unsharpened, which keeps noise in the sky from being sharpened. Masking limits the sharpening to edges: at 0 it applies everywhere, and at 1 only to the strongest edges. For larger structure, use Clarity in Tone and color."
        }))
    }

    /// A Multiscale HDR or HDR to SDR step's controls: what Multiscale HDR
    /// works on, then a slider each, with an eyedropper on the one that is a
    /// brightness of the picture.
    pub(super) fn multiscale_controls(
        &self,
        id: Uuid,
        operation: &str,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::multiscale_step::{shown, BRIGHTNESSES, TO_SDR};
        use crate::studio_model::{
            MultiscaleOf, MULTISCALE_MODE, MULTISCALE_MODES, MULTISCALE_MODE_LABEL,
        };
        let to_sdr = operation == TO_SDR;
        let hdr = self.document.headroom.is_some();
        let works_on = MultiscaleOf::of(settings);
        let mut block = column();
        if !to_sdr {
            let mut choices = Self::choice_row();
            for (index, (choice, label)) in MULTISCALE_MODES.into_iter().enumerate() {
                let operation = operation.to_string();
                let settings = settings.clone();
                choices = choices.child(Self::act(
                    label,
                    ("multiscale-mode", index),
                    choice == works_on,
                    cx,
                    move |this| {
                        let mut settings = if settings.is_object() {
                            settings.clone()
                        } else {
                            crate::multiscale_step::new_settings(&operation)
                        };
                        settings[MULTISCALE_MODE] = choice.word().into();
                        this.document.set_step_settings(id, settings);
                    },
                ));
            }
            block = block.child(Self::field(MULTISCALE_MODE_LABEL, choices));
        }
        for (index, control) in shown(operation, settings) {
            let value = control.value(settings);
            let slider = SliderId::FinishParam(index);
            let row =
                self.labelled_slider(control.labelled(value), slider, control.position(value), cx);
            block = block.child(if BRIGHTNESSES.contains(&control.key) {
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
        if works_on == MultiscaleOf::DarkStructure {
            return block.children(Self::help(
                "Makes areas darker than their surroundings darker still, so a dark nebula or a dust lane stands out from what is behind it. Areas as bright as their surroundings, and brighter ones, stay as they are. Amount sets how much darker; at 0 the step changes nothing. Scale is the size, in pixels of the picture, of the surroundings each area is compared with: raise it for broad clouds and lower it for thin lanes. Protect below keeps the darkest sky as it is: the step changes nothing where the surroundings are darker than this, so raise it if the empty sky turns blotchy. The eyedropper sets Protect below from a click on the picture. To limit the step to one cloud, paint a mask on it.",
            ));
        }
        block
            .when(!hdr, |block| {
                block.child(Self::note(
                    "This picture is not HDR, so the step compresses bright areas beneath white whatever Into headroom is. To lift them above white, turn on HDR in the top bar or under Final picture.",
                ))
            })
            .children(Self::help(
                "Changes the large-scale brightness of the bright areas of the picture, such as a nebula's or a galaxy's core, and keeps the fine detail in them. To bring out a dark nebula or a dust lane instead, choose Dark structure beside Areas. Amount sets how far the brightness moves; at 0 the step changes nothing. Starts at is the brightness where the step begins: darker areas stay as they are. Scale is the size, in pixels of the picture, above which structure counts as large-scale; smaller structure is detail and is kept. Detail strengthens the detail where the brightness moved; at 0 the detail keeps the contrast it had. Into headroom chooses where the change goes: at 0 the bright areas are compressed beneath white; at 1 they rise above white into the HDR headroom; between, some of each. The eyedropper sets Starts at from a click on the picture.",
            ))
    }

    /// How an output stretch treats the channels: one curve for all three,
    /// a curve for each, or one curve for the luminance that keeps each
    /// pixel's color.
    pub(super) fn channels_field(
        &self,
        id: Uuid,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // The step's own treatment of color, or Seiza's when it has none.
        let filled =
            crate::studio_model::filled_settings(flow_operations::OUTPUT_STRETCH, settings);
        let current = filled["color_strategy"].as_str().unwrap_or_default();
        let mut choices = Self::choice_row();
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
}
