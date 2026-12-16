//! The inspector for a step, wherever the document keeps it, and what the
//! step applies to.

use super::super::top_bar::tip;
use super::*;

/// Where the document keeps a step the inspector shows.
pub(super) enum StepAt<'a> {
    /// A step of the inputs, as listed under `channel`.
    Input { channel: &'a str, id: Uuid },
    /// The step an adjustment layer holds.
    Holder(&'a LayerRecord),
    /// A layer's own step.
    Own { layer: Uuid, id: Uuid },
}

impl Studio {
    /// Where an adjustment or a tool applies, as a row of choices
    /// ([`Self::scope_choices`]). A click moves it there and selects it.
    /// `None` for a step with no choice to make.
    pub(super) fn applies_to_block(&self, step: Uuid, cx: &mut Context<Self>) -> Option<gpui::Div> {
        self.scope_block(step, None, cx)
    }

    /// Where a step of the inputs applies, listed under `channel`, as a row
    /// of choices ([`Self::scope_choices`]). `None` for a step with no
    /// choice to make.
    pub(super) fn input_applies_to_block(
        &self,
        step: Uuid,
        channel: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        self.scope_block(step, Some(channel), cx)
    }

    pub(super) fn scope_block(
        &self,
        step: Uuid,
        channel: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let choices = self.scope_choices(step, channel)?;
        let help = choices.help;
        let row = choices
            .choices
            .into_iter()
            .fold(Self::choice_flow(), |row, choice| {
                let on = choice.on;
                row.child(Self::act(choice.label, choice.id, on, cx, move |this| {
                    this.choose_scope(step, &choice.scope);
                }))
            });
        Some(
            column()
                .child(Self::field("Applies to", row))
                .children(Self::help(help)),
        )
    }

    pub(super) fn inspect_adjustment_layer(
        &self,
        layer: &LayerRecord,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.inspect_step(StepAt::Holder(layer), cx)
    }

    /// An adjustment layer that changes the layers beneath it as a Finish
    /// step changes the picture: a stretch, Tone, a heal or a tool.
    pub(super) fn inspect_step_layer(
        &self,
        layer: &LayerRecord,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.inspect_step(StepAt::Holder(layer), cx)
    }

    pub(super) fn inspect_layer_step(
        &self,
        layer: Uuid,
        id: Uuid,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.inspect_step(StepAt::Own { layer, id }, cx)
    }

    pub(super) fn inspect_input_step(
        &self,
        channel: &str,
        id: Uuid,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.inspect_step(StepAt::Input { channel, id }, cx)
    }

    /// The inspector for a step, wherever the document keeps it: a step of
    /// the inputs, an adjustment layer, a layer's own step, or a step of
    /// the whole picture. Every one shows the same blocks in the same
    /// order: what it is and what it applies to, its controls, its tool's
    /// state, **Applies to** and its mask. What can be done with the row as
    /// a whole is in the bar beneath ([`Self::row_bar`]).
    pub(super) fn inspect_step(&self, at: StepAt, cx: &mut Context<Self>) -> AnyElement {
        let found = match &at {
            StepAt::Input { id, .. } | StepAt::Own { id, .. } => self.document.step(*id),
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
        };
        // Its controls. An adjustment layer shows while it is visible, at
        // its layer's opacity, which are what a step's own switch and
        // opacity are elsewhere; its mask has a block of its own.
        let controls = match &at {
            StepAt::Holder(_) if self.selected_step_layer().is_some() => {
                let mut shown = self
                    .document
                    .step_as_applied(id)
                    .map_or_else(|| step.clone(), |(_, applied)| applied);
                shown.mask = None;
                self.step_controls(StageKind::Finish, &shown, cx)
            }
            StepAt::Holder(layer) => {
                let slider = match &step.kind {
                    StepKind::Operation {
                        operation,
                        settings,
                        ..
                    } => amount_range(operation).map(|(low, high)| {
                        self.value_slider(
                            crate::studio::sliders::SliderValue::new(
                                operation.to_string(),
                                amount_in(operation, settings),
                                low,
                                high,
                                false,
                            ),
                            SliderId::LayerAmount,
                            301,
                            cx,
                        )
                        .into_any_element()
                    }),
                    StepKind::Heal { .. } => None,
                };
                Panel::new()
                    .group()
                    .children(slider)
                    .child(self.labelled_slider(
                        format!("{} {:.0}%", opacity_label(), layer.opacity * 100.0),
                        SliderId::Opacity,
                        layer.opacity,
                        cx,
                    ))
            }
            _ => self.step_controls(stage, step, cx),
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
        });
        let combined = match &at {
            StepAt::Input { .. } => self.combined_block(stage, step, cx),
            _ => None,
        };
        let runs = self.star_removal_runs_block(id, cx);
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
            _ if heal => Vec::new(),
            StepAt::Input { .. } if !self.can_mask() => Vec::new(),
            _ => Self::help("Paint with the mask brush to limit where this applies.")
                .map(IntoElement::into_any_element)
                .into_iter()
                .collect(),
        };
        let order_help = match &at {
            StepAt::Input { .. } => STEP_ORDER_HELP,
            StepAt::Holder(_) => LAYER_ORDER_HELP,
            StepAt::Own { .. } => "",
        };
        // What only a step of the inputs has: a background extraction's
        // method and protected regions, and whose settings these are.
        let mut protected = None;
        let mut settings_for = None;
        if let StepAt::Input { channel, .. } = &at {
            if name == flow_operations::BACKGROUND {
                protected = Some(self.protect_block(id, cx));
            }
            settings_for = self.settings_for_block(stage, step, channel, cx);
        }
        // An adjustment layer's masks are in a group with a name; any other
        // step's are among its controls.
        let masks = match &at {
            StepAt::Holder(_) => Panel::new().named("Mask"),
            _ => Panel::new().group(),
        }
        .children(mask);
        Panel::new()
            .child(Self::title(title, words))
            .with(controls)
            .group()
            .children(protected)
            .when_some(tool_block, |pane, block| pane.named("Tool").child(block))
            .group()
            .children(runs)
            .children(applies_to)
            .children(combined)
            .children(settings_for)
            .with(masks)
            .group()
            .children(Self::help(order_help).filter(|_| !order_help.is_empty()))
            .into_any_element()
    }

    /// Whose settings an input's step has: those every input shares, or the
    /// input's own. `None` for a step with no shared one behind it.
    fn settings_for_block(
        &self,
        stage: StageKind,
        step: &StepRecord,
        channel: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !crate::studio_model::replaces_shared_step(stage, step) {
            return None;
        }
        let id = step.id;
        let own = match &step.band {
            None => false,
            Some(band) => {
                crate::studio_model::shared_step_of(&self.document, id)?;
                if band != channel {
                    return None;
                }
                true
            }
        };
        let input = self.document.input_label(channel);
        let channel = channel.to_string();
        Some(
            column()
                .child(Self::field(
                    "Settings for",
                    Self::choice_row()
                        .child(
                            Self::act("All inputs", "settings-shared", !own, cx, move |this| {
                                if own {
                                    this.follow_shared_step(id);
                                }
                            })
                            .tooltip(tip("All inputs", "Change them together")),
                        )
                        .child(
                            Self::act(
                                format!("{input} only"),
                                "settings-own",
                                own,
                                cx,
                                move |this| {
                                    if let Some(own) =
                                        own_step_for_channel(&mut this.document, id, &channel)
                                    {
                                        this.select(Row::InputStep {
                                            channel: channel.clone(),
                                            step: own,
                                        });
                                    }
                                },
                            )
                            .tooltip(tip(
                                format!("{input} only"),
                                format!("Change {input} and leave the others"),
                            )),
                        ),
                ))
                .children(Self::help(
                    "With All inputs, a change here changes every input that shares this step. Choose one input to give it its own copy, which you can then change by itself.",
                )),
        )
    }

    /// Goes from an input's own step back to the one every input shares.
    /// The bar under the inspector asks first when that loses settings.
    fn follow_shared_step(&mut self, own: Uuid) {
        let Some(shared) = crate::studio_model::shared_step_of(&self.document, own) else {
            return;
        };
        let kind = |id| self.document.step(id).map(|(_, step)| step.kind.clone());
        if kind(own) == kind(shared) {
            self.remove_own_step(own, shared);
        } else {
            self.confirm_remove = Some(own);
        }
    }

    /// Removes an input's own step and selects the shared one that then
    /// applies to the input.
    pub(in crate::studio) fn remove_own_step(&mut self, own: Uuid, shared: Uuid) {
        let Some(channel) = self
            .document
            .step(own)
            .and_then(|(_, step)| step.band.clone())
        else {
            return;
        };
        self.document.remove_step(own);
        self.select(Row::InputStep {
            channel,
            step: shared,
        });
    }

    /// For a Star removal step: whether it runs before the stretch, on the
    /// linear inputs, or after it, on the layers as they are drawn
    /// ([`crate::studio_model::Document::set_star_removal_runs`]). `None`
    /// for any other step.
    pub(super) fn star_removal_runs_block(
        &self,
        step: Uuid,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        use crate::studio_model::{StarRemovalRuns, STAR_REMOVAL_RUNS_HELP};
        let now = self.document.star_removal_runs(step)?;
        // A row that wraps, as Applies to has, in a narrow inspector.
        let choices = StarRemovalRuns::ALL
            .into_iter()
            .fold(Self::choice_flow(), |row, runs| {
                let id = match runs {
                    StarRemovalRuns::BeforeStretch => "runs-before-stretch",
                    StarRemovalRuns::AfterStretch => "runs-after-stretch",
                };
                row.child(Self::act(runs.label(), id, runs == now, cx, move |this| {
                    // A refusal is shown in the status line.
                    let _ = this.set_star_removal_runs(step, runs);
                }))
            });
        // The Seiza star removal model stays before the stretch: After the
        // stretch is refused, and this says why before a person tries.
        let linear_only = self
            .document
            .step(step)
            .and_then(|(_, record)| crate::studio_model::tool_of(record))
            .and_then(|tool| tool["provider"].as_str())
            .is_some_and(psf_studio_core::tools::steps::before_stretch_only);
        Some(
            column()
                .child(Self::field("Removes stars", choices))
                .children(
                    linear_only
                        .then(|| {
                            Self::help(
                                "The Seiza star removal model reads linear images, so it removes stars before the stretch only.",
                            )
                        })
                        .flatten(),
                )
                .children(Self::help(STAR_REMOVAL_RUNS_HELP)),
        )
    }

    /// Moves a Star removal step to run before the stretch or after it,
    /// and selects it where it now is. A step that cannot move, because no
    /// layer shows its inputs, stays, and the status line explains why.
    pub(crate) fn set_star_removal_runs(
        &mut self,
        step: Uuid,
        runs: crate::studio_model::StarRemovalRuns,
    ) -> Result<(), String> {
        match self.document.set_star_removal_runs(step, runs) {
            Ok(row) => {
                self.selected = row;
                Ok(())
            }
            Err(error) => {
                // The reason alone: the document is not at fault.
                let error = match error {
                    crate::studio_model::StudioError::Document(why) => why,
                    other => other.to_string(),
                };
                let why = format!("Star removal stays where it is: {error}.");
                self.say(&why);
                Err(why)
            }
        }
    }

    /// For an adjustment of a group of inputs: whether it changes each
    /// input on its own or works on them combined, where one group of
    /// layers shows them all. `None` for any other step.
    pub(super) fn combined_block(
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
                    Self::choice_row()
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
    pub(super) fn input_step_words(
        &self,
        stage: StageKind,
        step: &StepRecord,
        channel: &str,
    ) -> String {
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
            format!("Applies to {} only.", self.document.input_label(channel))
        }
    }
}
