//! The inspector for an input, a group of inputs and an input's stack:
//! what the input is, how its stars are stretched, and its deconvolution
//! and continuum.

use super::*;
use crate::studio::tools::ContinuumSetting;
use psf_studio_core::color::{ColorContinuum, ContinuumColors};

impl Studio {
    /// The head of a group of inputs, such as R, G and B or their stars.
    /// The canvas shows its first input after its steps.
    pub(super) fn inspect_input_group(
        &self,
        band: &str,
        first: &str,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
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
                    self.document.input_label(first)
                ),
            ))
            .children(Self::help(
                "The steps listed right under the group apply to each of its inputs; a tool there runs on them combined into one color image. Each input lists the steps that are its own beneath it. Applies to on any step moves it between one input, the group and every input.",
            ))
            .into_any_element()
    }

    /// The head of an input's group: the input as a whole. What its file
    /// is belongs to its Stack row ([`Self::inspect_input_stack`]).
    pub(super) fn inspect_input(&self, channel: &str, cx: &mut Context<Self>) -> AnyElement {
        let label = self.document.input_label(channel);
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
                super::super::panes::counted(all, "step")
            ),
            (all, on) => format!(
                "The canvas shows it after the {on} of its {} that are on, as the layers receive it.",
                super::super::panes::counted(all, "step")
            ),
        };
        let stack = self.document.input_stack_label(channel);
        Panel::new()
            .child(Self::title(format!("{label} input"), applied))
            .children(Self::help(format!(
                "Its steps are listed under it, the last to run on top. {stack}, the bottom row, shows it before any step."
            )))
            .group()
            .children(channel.is_stack().then(|| self.input_name_block(channel, cx)))
            .child(self.routes_block(channel, cx))
            .children(self.stars_stretch_block(channel, cx))
            .children(self.continuum_block(channel, cx))
            .child(self.zoom_notes(channel))
            .named("Tools")
            .children(self.deconvolution_block(channel, cx))
            .child(self.tools_block(channel, cx))
            .into_any_element()
    }

    /// The name the picture shows for a stack, which a click turns into a
    /// field to rename it.
    fn input_name_block(&self, channel: &str, cx: &mut Context<Self>) -> gpui::Div {
        use super::super::panes::{CONTROL, QUIET, SELECTED, TEXT};
        let label = self.document.input_label(channel);
        let named = self.document.input_name(channel).is_some();
        let typing = self
            .input_renaming
            .as_ref()
            .filter(|(input, _)| input == channel)
            .map(|(_, typed)| typed.clone());
        let block = column();
        let Some(typed) = typing else {
            let input = channel.to_string();
            let field = div()
                .id("input-name")
                .px_2()
                .py_0p5()
                .rounded_sm()
                .cursor_text()
                .text_xs()
                .hover(|name| name.bg(rgb(CONTROL)))
                .child(label.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    let focus = this
                        .input_rename_focus
                        .get_or_insert_with(|| cx.focus_handle())
                        .clone();
                    let typed = this
                        .document
                        .input_name(&input)
                        .unwrap_or_default()
                        .to_string();
                    this.input_renaming = Some((input.clone(), typed));
                    focus.focus(window, cx);
                    cx.notify();
                }));
            let input = channel.to_string();
            return block
                .child(Self::field("Name", field))
                .child(Self::note(format!(
                    "Click the name to change it. Tools and the MCP server still refer to this input as {channel}."
                )))
                .when(named, |block| {
                    block.child(Self::actions().child(Self::act(
                        "Use the default name",
                        "input-name-default",
                        false,
                        cx,
                        move |this| {
                            this.rename_input(&input, "");
                        },
                    )))
                });
        };
        let focus = self
            .input_rename_focus
            .clone()
            .unwrap_or_else(|| cx.focus_handle());
        let default = self.document.automatic_input_label(channel);
        let caret = "▏";
        let shown = if typed.is_empty() {
            div()
                .text_color(rgb(QUIET))
                .child(format!("{caret}{default}"))
        } else {
            div().text_color(rgb(TEXT)).child(format!("{typed}{caret}"))
        };
        block
            .child(
                div()
                    .id("input-name-field")
                    .track_focus(&focus)
                    .min_w(px(160.0))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(rgb(CONTROL))
                    .border_1()
                    .border_color(rgb(SELECTED))
                    .text_xs()
                    .cursor_text()
                    .child(shown)
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        let keystroke = &event.keystroke;
                        let Some((_, field)) = this.input_renaming.as_mut() else {
                            return;
                        };
                        if keystroke.modifiers.secondary(cx) && keystroke.key == "v" {
                            if let Some(text) =
                                cx.read_from_clipboard().and_then(|item| item.text())
                            {
                                field.push_str(text.trim());
                            }
                        } else if keystroke.key == "backspace" {
                            if keystroke.modifiers.alt || keystroke.modifiers.secondary(cx) {
                                field.clear();
                            } else {
                                field.pop();
                            }
                        } else if keystroke.key == "enter" {
                            if let Some((input, typed)) = this.input_renaming.take() {
                                this.rename_input(&input, &typed);
                            }
                        } else if keystroke.key == "escape" {
                            this.input_renaming = None;
                        } else if !keystroke.modifiers.secondary(cx)
                            && !keystroke.modifiers.control
                            && let Some(letters) = &keystroke.key_char
                        {
                            field.push_str(letters);
                        } else {
                            return;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(Self::note(format!(
                "Press Return to save or Esc to cancel. Leave the field empty to use {default}."
            )))
    }

    /// Names the stack `input` as the picture shows it, or gives it back
    /// its default name when `name` is empty. The rename is an edit: it can
    /// be undone, and it is saved. Returns whether `input` is one of the
    /// picture's stacks.
    pub(crate) fn rename_input(&mut self, input: &str, name: &str) -> bool {
        let before = self.document.input_label(input);
        if !self.document.rename_input(input, name) {
            return false;
        }
        if self.document.input_label(input) != before {
            self.note_edit();
            self.save_document();
        }
        true
    }

    /// The bottom row of an input's group: the input before any step, and
    /// what is known of its file. The row has no switch and cannot be moved
    /// or removed. A stack's row says what happens to its empty edges.
    pub(super) fn inspect_input_stack(&self, channel: &str, cx: &mut Context<Self>) -> AnyElement {
        let label = self.document.input_label(channel);
        let (title, what) = if let Some(input) = channel.stars_of() {
            (
                self.document.input_stack_label(channel),
                format!(
                    "The stars a star removal took out of {}, before any step of their own. They are made when the tools run.",
                    self.document.input_label(input)
                ),
            )
        } else if let Some((input, made)) = channel.made().filter(|_| channel.is_star_part()) {
            // Halos and spikes go back to the stars, and galaxies to the
            // starless image.
            let back = if made == crate::studio_model::Made::Galaxies {
                "leave them in the starless image"
            } else {
                "put them back with the stars"
            };
            (
                self.document.input_stack_label(channel),
                format!(
                    "The {} a star removal took out of {}, as an input of their own. They are made when the tools run. To {back}, turn off Separate {} on the Star removal step.",
                    made.word(),
                    self.document.input_label(input),
                    made.word()
                ),
            )
        } else if let Some(input) = channel.line_of() {
            (
                self.document.input_stack_label(channel),
                format!(
                    "{} with the continuum under it subtracted, before any step of its own. It is made when the tools run.",
                    self.document.input_label(input)
                ),
            )
        } else if channel.is_sum() {
            let lines = crate::studio_model::sum_inputs(channel, &self.document.channels())
                .unwrap_or_default()
                .iter()
                .map(|line| self.document.input_label(line))
                .collect::<Vec<_>>()
                .join(", ");
            (
                self.document.input_stack_label(channel),
                format!(
                    "{lines} added together while they are still linear, before any step of the sum's own. It is made when the tools run. Select its Weighted sum step to set each input's weight."
                ),
            )
        } else {
            (
                format!("{label} stack"),
                "The channel stack as it was made, before any step. Every step of this input starts from it, so you cannot turn it off, move it or remove it.".to_string(),
            )
        };
        // The stars and the line of an input come from that input's file.
        let of = channel.stack();
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        let mut facts = vec![format!("Input: {}", self.document.input_label(of))];
        if width > 0 && height > 0 {
            facts.push(format!("Size: {width} × {height} pixels"));
        }
        let recorded = self.stack_facts_of(of);
        // The facts are read within a moment of the row being selected.
        // Until then nothing is known about the folder's list.
        let unlisted = recorded.is_none() && self.stack_facts_read();
        if let Some(recorded) = recorded {
            facts.extend(stack_fact_lines(recorded));
        }
        Panel::new()
            .child(Self::title(title, what))
            .named("File")
            .children(facts.iter().map(|line| {
                let (label, value) = line.split_once(": ").unwrap_or(("", line));
                Self::reading(label.to_string(), value.to_string())
            }))
            .when(unlisted, |pane| {
                pane.child(Self::note(
                    "This picture's folder does not list the stack's file: a picture opened from a server reads the server's stacks.",
                ))
            })
            .named("Maps")
            .children(self.stack_maps_block(channel))
            .group()
            .children(self.short_exposures_block(channel, cx))
            .group()
            .children(channel.is_stack().then(|| self.empty_edges_block(channel, cx)))
            .into_any_element()
    }

    /// For an input's stack: which of the picture's other stacks of the
    /// same channel fills its saturated parts. `None` for a channel with
    /// one stack.
    fn short_exposures_block(&self, channel: &str, cx: &mut Context<Self>) -> Option<gpui::Div> {
        use crate::studio_model::{short_exposures, short_exposures_offered};
        if !channel.is_stack() {
            return None;
        }
        let offered = short_exposures_offered(&self.document, channel);
        if offered.is_empty() {
            return None;
        }
        let chosen = short_exposures(&self.document, channel);
        let picks = std::iter::once(None)
            .chain(offered.into_iter().map(Some))
            .enumerate()
            .map(|(at, from)| {
                let label = match &from {
                    Some(from) => self.document.input_label(from),
                    None => "None".to_string(),
                };
                let channel = channel.to_string();
                Self::pick(
                    label,
                    (SharedString::from("short-exposures"), at),
                    from == chosen,
                    cx,
                    move |this| {
                        this.document.set_short_exposures(&channel, from.as_deref());
                    },
                )
            })
            .collect();
        let waits = self.inputs_to_run().iter().any(|input| input == channel);
        let found = match (&chosen, self.short_exposures_as_made(channel), waits) {
            (_, _, true) => {
                Some("PSF Studio reads the stack again when the tools next run.".to_string())
            }
            (Some(_), Some(words), false) => Some(words.to_string()),
            _ => None,
        };
        Some(
            column()
                .child(Self::group_name("Saturated parts"))
                .child(Self::field(
                    "Fill from",
                    self.menu("short-exposures", "Choose", picks, cx),
                ))
                .children(found.map(|found| div().text_xs().child(found)))
                .children(Self::help(
                    "Where this stack is too bright to show detail, such as the core of a nebula or of a bright galaxy, PSF Studio can use another stack of the same filter, made of shorter exposures. It matches the brightness of the two stacks and blends them, so no edge shows. The rest of the picture keeps this stack, which has less noise. For a color picture, choose one for red, green and blue alike. A change takes effect when the tools next run.",
                )),
        )
    }

    /// For an input's stack: how much of it is empty edge, and whether
    /// preparing the picture leaves those pixels out or keeps them.
    fn empty_edges_block(&self, channel: &str, cx: &mut Context<Self>) -> gpui::Div {
        let kept = crate::studio_model::keeps_empty_edges(&self.document, channel);
        let waits = self.inputs_to_run().iter().any(|input| input == channel);
        let found = match (self.empty_edges_found(channel), kept, waits) {
            (_, _, true) => "PSF Studio reads the stack again when the tools next run.".to_string(),
            (_, true, false) => "The stack is read as it is.".to_string(),
            (Some(Some(share)), false, false) => format!(
                "{} of this stack is empty edge. Those pixels are left out.",
                psf_studio_core::prepare::share_words(share)
            ),
            (Some(None), false, false) => "This stack has no empty edges.".to_string(),
            (None, false, false) => {
                "Not looked for yet. PSF Studio looks when the tools next run.".to_string()
            }
        };
        let mut block = column();
        if let Some(step) = crate::studio_model::source_step(&self.document, channel)
            && let StepKind::Operation { settings, .. } = &step.kind
        {
            block = block.child(self.choices_and_switches(
                "channel-stack",
                flow_operations::CHANNEL_STACK,
                step.id,
                settings,
                self.document.control_context(step.id),
                cx,
            ));
        }
        block
            .child(div().text_xs().child(found))
            .children(Self::help(
                "Some stacks have edges with no picture in them: where the frames did not overlap, around a mosaic panel, or in the corners of a rotated field. Many programs fill those edges with 0. PSF Studio finds them when it prepares the picture and leaves them out. They do not count as dark sky when a step measures the picture, the tools do not work on them, and the automatic crop removes them. Choose Kept only if this stack has real pixels at 0 along its edge. A change takes effect when the tools next run.",
            ))
    }

    /// For an input as stacked: its Deconvolution step, or a button that
    /// adds one. The stars and the line taken out of an input have none.
    pub(super) fn deconvolution_block(
        &self,
        channel: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !channel.is_stack() {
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
                .child(Self::field("Deconvolution", match own {
                    None => Self::actions().child(Self::act("Add deconvolution", "add-deconvolution", false, cx, move |this| {
                        this.add_deconvolution(&channel)
                    })),
                    Some(step) => Self::actions().child(Self::act("Show Deconvolution settings", "show-deconvolution", false, cx, move |this| {
                        this.selected = Row::InputStep {
                            channel: channel.clone(),
                            step,
                        };
                    })),
                }))
                .children(Self::help(
                    "Sharpens this input before its tools and its stretch, with Seiza's damped Richardson–Lucy deconvolution. It runs when the tools run; the toolbar lists the input until then.",
                )),
        )
    }

    /// A Deconvolution step's settings, each a slider.
    pub(super) fn deconvolution_controls(
        &self,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut block = column();
        for (index, (key, label, low, high)) in super::super::panes::DECONVOLUTION_SETTINGS
            .iter()
            .enumerate()
        {
            let value = super::super::panes::deconvolution_value(settings, key, *low);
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
    pub(super) fn stars_stretch_block(
        &self,
        channel: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let input = channel.stars_of()?.to_string();
        let star_stretch = self.star_stretch();
        // The stars a Star stretch would stretch with these.
        let together =
            crate::studio_model::nesting_group(&self.document, channel).map(|(_, members)| {
                members
                    .iter()
                    .map(|member| self.document.input_label(member))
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
        let choices = Self::choice_row()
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
        let label = self.document.input_label(&input);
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
            "A change to or from Star stretch prepares the stars again, which takes a few seconds: the tools run automatically, or when you click Run tools if automatic runs are off.",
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
    pub(super) fn own_stars_stretch(&self, channel: &str) -> Option<Uuid> {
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

    /// The Star stretch's sliders for how its stars rise above white:
    /// Headroom from, the stars' brightness where they start to, and
    /// Headroom amount, how far toward the picture's peak the brightest
    /// star goes. In an SDR picture the stars come back under white with
    /// their colors kept. None with no Star stretch.
    pub(in super::super) fn star_hdr_sliders(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some((id, _, _)) = self.star_stretch() else {
            return Vec::new();
        };
        let hdr = self.document.headroom.is_some();
        let knee = self
            .document
            .hdr_knee
            .unwrap_or(crate::studio_model::DEFAULT_HDR_KNEE);
        let settings = match self.document.step(id).map(|(_, step)| &step.kind) {
            Some(StepKind::Operation { settings, .. }) => settings.clone(),
            _ => return Vec::new(),
        };
        let (from, amount) = crate::studio_model::star_hdr(&settings, f64::from(knee));
        let preserve = crate::studio_model::star_preserve_highlights(&settings);
        let keeps_color = crate::studio_model::star_keeps_color(&settings);
        let mut sliders = vec![
            self.labelled_slider(
                format!("Preserve highlights {preserve:.2}"),
                SliderId::StarPreserveHighlights,
                preserve as f32,
                cx,
            )
            .into_any_element(),
            Self::field(
                "Keep star color",
                Self::on_off("star-keep-color", keeps_color, cx, move |this, on| {
                    this.set_star_setting(id, crate::studio_model::STAR_KEEP_COLOR, on);
                }),
            )
            .into_any_element(),
        ];
        sliders.extend(
            Self::help(
                "Preserve highlights holds the brightest stars back from white, more at a higher setting, so red, green and blue keep their difference in the core; at 0 every bright star is white. Keep star color finds each star, measures its color from all of its light outside the core, and draws the whole star in that one color. It applies to stars of red, green and blue stretched together. With it on, the stars are worked out again from the whole image when you change the Star stretch, which takes a few seconds.",
            )
            .map(IntoElement::into_any_element),
        );
        sliders.extend([
            Self::heading("Headroom").into_any_element(),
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
        ]);
        sliders.extend(
            Self::help(
                if hdr {
                    "Stars brighter than Headroom from become brighter than white, by up to Headroom amount of the picture's headroom at 100%. At 0% the stars end at white. Lower Headroom from to include fainter stars and more of each star's glow."
                } else {
                    "Headroom amount gives bright stars more color. Each of a star's channels rises above white by its own brightness, and PSF Studio then brings the star back under white with its channels scaled alike, so a blue star's blue stays well above its red where the curve alone would draw them both near white. At 0% the stars are stretched as before. Stars brighter than Headroom from are changed; lower it to give fainter stars and more of each star's glow the same color. With Headroom amount above 0% the stars are worked out again from the whole image when a setting changes, which takes a few seconds."
                },
            )
            .map(IntoElement::into_any_element),
        );
        sliders
    }

    /// For a group of layers that shows stars: whether a Star stretch
    /// stretches them, with its amount.
    pub(super) fn group_star_stretch_block(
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
            if band.stars_of().is_some_and(|input| {
                crate::studio_model::stars_follow_star_stretch(&self.document, input)
            }))
        });
        let amount = self.star_stretch().map(|(_, _, amount)| amount);
        Some(
            column()
                .child(Self::field(
                    "Stretch",
                    Self::choice_row()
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
                    "A change to or from Star stretch prepares the stars again, which takes a few seconds: the tools run automatically, or when you click Run tools if automatic runs are off.",
                )),
        )
    }

    /// Gives the stars `channel` a Stretch step of their own, a copy of
    /// their input's, and selects it.
    pub(super) fn give_stars_a_stretch(&mut self, channel: &str, input: &str) {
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
    /// which adds the line as an input of its own. While it is, each input
    /// the subtraction reads, a line or R, G or B, shows where its stack
    /// saturates ([`Self::saturation_block`]).
    pub(super) fn continuum_block(
        &self,
        channel: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let line = ["ha", "oiii", "sii"].contains(&channel);
        let on = self.continuum_step().is_some();
        if !line && !(on && ["red", "green", "blue"].contains(&channel)) {
            return None;
        }
        Some(
            column()
                .when(line, |block| {
                    block
                        .child(Self::field(
                            "Continuum",
                            Self::choice_row()
                                .child(Self::act("Keep", "continuum-keep", !on, cx, |this| {
                                    this.set_continuum(false)
                                }))
                                .child(Self::act(
                                    "Subtract",
                                    "continuum-subtract",
                                    on,
                                    cx,
                                    |this| this.set_continuum(true),
                                )),
                        ))
                        .children(Self::help(
                            "Subtract applies to Ha, OIII and SII together. It fits the broadband light under each line from the R, G and B stacks and adds each line without that light as an input, such as Ha line. Run tools to prepare the store with them.",
                        ))
                        .children(on.then(|| self.continuum_color_block(cx)))
                })
                .children(on.then(|| self.saturation_block(channel, cx))),
        )
    }

    /// Whose colors the continuum follows, with the settings of that choice.
    fn continuum_color_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let color = self.continuum_color();
        let colors = color.map(|color| color.colors);
        let choose = move |colors: Option<ContinuumColors>| {
            move |this: &mut Self| {
                let held = this.continuum_color().unwrap_or_default();
                this.set_continuum_color(colors.map(|colors| ColorContinuum { colors, ..held }));
            }
        };
        let choices = [
            ("Stars", "continuum-stars", Some(ContinuumColors::Stars)),
            ("Galaxy", "continuum-galaxy", Some(ContinuumColors::Galaxy)),
            ("One scale", "continuum-one-scale", None),
        ]
        .into_iter()
        .fold(Self::choice_row(), |row, (label, id, choice)| {
            row.child(Self::act(label, id, colors == choice, cx, choose(choice)))
        });
        let shown: &[ContinuumSetting] = match colors {
            None => &[],
            Some(ContinuumColors::Stars) => &[ContinuumSetting::Strength],
            Some(ContinuumColors::Galaxy) => &[
                ContinuumSetting::Strength,
                ContinuumSetting::CoreStrength,
                ContinuumSetting::Edge,
            ],
        };
        let sliders = color.into_iter().flat_map(|color| {
            shown.iter().enumerate().map(move |(at, setting)| {
                let [low, high] = setting.range();
                let value = crate::studio::sliders::SliderValue::new(
                    setting.label(),
                    setting.get(&color),
                    low,
                    high,
                    false,
                );
                (at, *setting, value)
            })
        });
        column()
            .child(Self::field("Method", choices))
            .children(sliders.map(|(at, setting, value)| {
                self.value_slider(value, SliderId::ContinuumColor(setting), at + 1, cx)
            }))
            .children(Self::help(match colors {
                Some(ContinuumColors::Stars) => {
                    "For nebulae. Field stars of every color set how much of two broadband stacks lies under each line: R and G under Ha and SII, G and B under OIII. Lower Strength if stars or the sky turn dark, and raise it if stars stay bright."
                }
                Some(ContinuumColors::Galaxy) => {
                    "For galaxies. The core, the disk and the arms each get a fit to their own color, and the stars around the galaxy are fitted as with Stars. It needs the R, G and B stacks, with their background gradients removed. Core strength changes the reddest third alone. Color cutoff is how many times the sky's noise the galaxy must reach: lower it to follow fainter arms."
                }
                None => {
                    "Each line has one scale, whatever the color. Ha and SII use the R stack alone."
                }
            }))
    }

    /// Where the input `channel`'s stack saturates, for continuum
    /// subtraction: the fit leaves out stars near that level, and fits only
    /// inputs whose saturation it knows. The level is the one set here, or
    /// else the one the stack's file declares; a stack PSF Guard made has a
    /// clipping map instead, which marks each saturated pixel.
    fn saturation_block(&self, channel: &str, cx: &mut Context<Self>) -> gpui::Div {
        let set = self.saturation_set(channel);
        let facts = self.stack_facts_of(channel);
        let declared = facts.and_then(|facts| facts.saturation);
        let mapped = facts.is_some_and(|facts| facts.clipping_map);
        let shown = set.or(declared.map(|(level, _)| level)).unwrap_or(0.0);
        let high = shown
            .max(declared.map_or(0.0, |(level, _)| level))
            .max(65535.0);
        let note = match (set, mapped, declared) {
            (Some(_), _, _) => "Set here.".to_string(),
            (None, true, _) => {
                "From the stack's clipping map, which marks each pixel that saturated.".to_string()
            }
            (None, false, Some((_, from))) => format!("From {from}."),
            (None, false, None) if !self.stack_facts_read() => String::new(),
            (None, false, None) => "Not given: the stack's file does not say where it saturates. Enter the level of the stack's saturated star cores to leave out stars that peak near it too.".to_string(),
        };
        // Without a clipping map, each run measures the stars that
        // saturated and shows them as a mask.
        let measured = (!mapped)
            .then(|| {
                self.document.masks().iter().find(|mask| {
                    mask.saturated_stars
                        .as_ref()
                        .is_some_and(|of| of.input == channel)
                })
            })
            .flatten()
            .map(|mask| {
                let count = mask.saturated_stars.as_ref().map_or(0, |of| of.stars.len());
                format!(
                    "{} measured as saturated: {}, under Masks.",
                    crate::studio::panes::counted(count, "star"),
                    mask.name
                )
            });
        let channel = channel.to_string();
        column()
            .child(self.value_slider(crate::studio::sliders::SliderValue::new("Saturation level", shown, 0.0, high, false), SliderId::SaturationLevel, 0, cx))
            .children((!note.is_empty()).then(|| div().text_xs().child(note)))
            .children(measured.map(|words| div().text_xs().child(words)))
            .children(set.is_some().then(|| {
                Self::actions().child(Self::act(
                    if mapped || declared.is_some() {
                        "Use the file's"
                    } else {
                        "Clear"
                    },
                    "saturation-from-file",
                    false,
                    cx,
                    move |this| this.set_saturation(&channel, None),
                ))
            }))
            .children(Self::help(
                "Where this stack's samples saturate, on its 16-bit scale: 65535 for a 16-bit stack, and for a WBPP master, whose 0 to 1 samples PSF Studio reads on that scale. Continuum subtraction leaves stars that peak near this level out of its fit. A level set here replaces the one the file gives. For a stack without a clipping map, each run also measures which stars saturated and leaves them out.",
            ))
    }
}
