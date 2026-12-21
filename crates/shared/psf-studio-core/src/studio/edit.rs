//! The edits of a document that need no canvas tool, as commands.
//!
//! PSF Guard's web page for a picture edits a document through these
//! commands and nothing else: [`apply_edits`] validates each against the
//! document and against the controls in [`super::controls`], and makes the
//! change with the document's own methods. Every other edit is PSF
//! Studio's, because it needs the canvas: see [`EDITOR_ONLY`].

use super::controls::{
    set_control, web_picture_steps, ControlContext, DEFAULT_HDR_KNEE, DEFAULT_HEADROOM, HDR_KNEE,
    HEADROOM, RANGE_BRIGHTEST, RANGE_MAX_FEATHER, RANGE_TOP_POSITION, ROLL_OFF_KNEE,
};
use super::flow_operations as op;
use super::palette::palettes_for;
use super::step_defaults::starting_settings;
use super::InputName;
use super::{
    BlendMode, Document, LayerSource, MaskRecord, StageKind, StepKind, StepRecord, StudioError,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::str::FromStr;
use uuid::Uuid;

/// What a person edits in PSF Studio, because it needs the canvas or a
/// file on their computer.
pub const EDITOR_ONLY: [&str; 9] = [
    "the crop and the rotation",
    "healing",
    "painting a mask",
    "making a mask or an input",
    "adding an input",
    "a layer that shows a file",
    "a reference image",
    "a tone curve's points",
    "the eyedropper",
];

/// One edit of a document that needs no canvas tool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "StudioEditCommand"))]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum EditCommand {
    /// Sets one setting of a step: the control at `path`
    /// ([`super::step_controls`]). A number is held to the control's range.
    SetStepSetting {
        step: Uuid,
        path: String,
        #[cfg_attr(feature = "ts", ts(type = "number | string | boolean"))]
        value: Value,
    },
    /// Turns a step on or off.
    SetStepEnabled { step: Uuid, enabled: bool },
    /// Sets the opacity of a step of a layer or of the picture, from 0 to 1.
    SetStepOpacity { step: Uuid, opacity: f64 },
    /// Shows or hides a layer or a group.
    SetLayerEnabled { layer: Uuid, enabled: bool },
    /// Sets a layer's or a group's opacity, from 0 to 1.
    SetLayerOpacity { layer: Uuid, opacity: f64 },
    /// Sets how a layer or a group blends with the layers beneath it.
    SetLayerBlend { layer: Uuid, blend: String },
    /// Adds a step on top of every layer, with the settings a step of
    /// `operation` starts with. `step` and `layer` are the ids the new step
    /// and its layer take; they are chosen when left out, and the command
    /// [`apply_edits`] returns has them, so the same commands applied again
    /// make the same document.
    AddPictureStep {
        operation: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        step: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        layer: Option<Uuid>,
    },
    /// Removes a step of the whole picture: an adjustment layer's step.
    RemovePictureStep { step: Uuid },
    /// Makes the picture HDR, or SDR.
    SetHdr { on: bool },
    /// Sets an HDR picture's headroom, in stops.
    SetHeadroom { stops: f64 },
    /// Sets an HDR picture's knee.
    SetKnee { knee: f64 },
    /// Replaces the layers that show inputs with a recipe's parts, or
    /// makes a partial recipe's changes to the picture as it is.
    ChooseRecipe { name: String },
    /// Replaces the layers a palette made with another palette's.
    ChoosePalette { name: String },
    /// Sets the numbers of a mask by brightness. `of` is the layer or the
    /// step the mask limits. A number left out stays as it is. `from` and
    /// `to` are brightnesses from 0 to the picture's peak: 1 for an SDR
    /// picture, and above 1 for an HDR one. `to` at or above 0.995 of the
    /// peak selects up to the brightest.
    SetRangeMask {
        of: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        from: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        to: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        softness: Option<f64>,
    },
    /// Writes one of the canned expressions into a Pixel math step: one
    /// of [`Document::pixel_math_templates`], by its name. The template
    /// replaces the expressions the step shows.
    UsePixelMathTemplate { step: Uuid, name: String },
}

/// The names of the commands, as a request writes them.
const COMMANDS: [&str; 15] = [
    "set_step_setting",
    "set_step_enabled",
    "set_step_opacity",
    "set_layer_enabled",
    "set_layer_opacity",
    "set_layer_blend",
    "add_picture_step",
    "remove_picture_step",
    "set_hdr",
    "set_headroom",
    "set_knee",
    "choose_recipe",
    "choose_palette",
    "set_range_mask",
    "use_pixel_math_template",
];

fn refused(reason: impl Into<String>) -> StudioError {
    StudioError::Document(reason.into())
}

impl EditCommand {
    /// Reads a command a request sent. A command this list does not have is
    /// refused with the commands there are and what PSF Studio edits.
    pub fn from_json(command: &Value) -> Result<Self, StudioError> {
        let name = command["command"].as_str().unwrap_or_default();
        if !COMMANDS.contains(&name) {
            return Err(refused(format!(
                "`{name}` is not an edit PSF Guard makes. It makes: {}. PSF Studio edits {}.",
                COMMANDS.join(", "),
                EDITOR_ONLY.join(", "),
            )));
        }
        serde_json::from_value(command.clone())
            .map_err(|error| refused(format!("`{name}` cannot be read: {error}")))
    }
}

/// A number a command gives, which must be finite.
fn number(value: f64, what: &str) -> Result<f64, StudioError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(refused(format!(
            "{what} takes a finite number, and was given {value}."
        )))
    }
}

impl Document {
    /// Whether `id` is the first Stretch step of its input that is on: the
    /// one that reads the input as stacked. An output stretch is not.
    pub fn is_first_stretch(&self, id: Uuid) -> bool {
        let Some((_, step)) = self.step(id) else {
            return false;
        };
        if step.kind.name() != op::STRETCH {
            return false;
        }
        self.stage(StageKind::Stretch)
            .steps
            .iter()
            .find(|other| {
                other.enabled && other.kind.name() == op::STRETCH && other.band == step.band
            })
            .is_none_or(|first| first.id == id)
    }

    /// What a step's controls need to know of the picture around the step.
    pub fn control_context(&self, step: Uuid) -> ControlContext {
        ControlContext {
            picture_hdr: self.headroom.is_some(),
            knee: f64::from(self.hdr_knee.unwrap_or(DEFAULT_HDR_KNEE)),
            first_stretch: self.is_first_stretch(step),
            line_input: None,
            stack_group: self
                .step(step)
                .and_then(|(_, step)| step.band.as_deref())
                .and_then(|band| {
                    let (group, _) = band.role_and_number();
                    super::stack_groups()
                        .map(|(name, _)| name)
                        .find(|name| band.is_stack() && *name == group)
                }),
            sum_level: self
                .step(step)
                .and_then(|(_, step)| step.band.as_deref())
                .filter(|band| band.is_sum())
                .and_then(|band| {
                    let (level, _) = band.role_and_number();
                    [
                        super::LINE_SUM_LEVEL,
                        super::SUPER_LUMINANCE_LEVEL,
                        super::COLOR_SUM_LEVEL,
                    ]
                    .into_iter()
                    .find(|sum| *sum == level)
                }),
        }
    }

    /// Sets how a layer blends. A layer that shows an input is named after
    /// its input, its color and its blend, so its name follows. Returns
    /// whether the document has the layer.
    pub fn set_layer_blend(&mut self, id: Uuid, blend: BlendMode) -> bool {
        let Some(layer) = self.layers().iter().find(|layer| layer.id == id) else {
            return false;
        };
        let name = match &layer.source {
            LayerSource::Band { band } => {
                Some(self.input_layer_name(band, layer.color.unwrap_or([1.0; 3]), blend))
            }
            _ => None,
        };
        let Some(layer) = self.layer_mut(id) else {
            return false;
        };
        layer.blend = blend;
        if let Some(name) = name {
            layer.name = name;
        }
        true
    }

    /// Makes the picture HDR with `headroom` stops, held to the headroom
    /// control's range, or SDR with `None`.
    pub fn set_headroom(&mut self, headroom: Option<f32>) {
        let (_, _, low, high) = HEADROOM;
        self.headroom = headroom.map(|stops| stops.clamp(low, high));
    }

    /// Sets the picture's HDR knee, held to the knee control's range.
    pub fn set_hdr_knee(&mut self, knee: f32) {
        let (_, _, low, high) = HDR_KNEE;
        self.hdr_knee = Some(knee.clamp(low, high));
    }

    /// Sets the space every exported file of the picture is written in;
    /// Display P3, the default, is kept as `None`.
    pub fn set_output_space(&mut self, space: seiza_compose::space::OutputSpace) {
        self.output_space =
            (space != seiza_compose::space::OutputSpace::DisplayP3).then_some(space);
    }

    /// The space every exported file of the picture is written in.
    pub fn output_space(&self) -> seiza_compose::space::OutputSpace {
        self.output_space
            .unwrap_or(seiza_compose::space::OutputSpace::DisplayP3)
    }

    /// Sets how a color outside the picture's output space is brought
    /// inside it in an exported file; relative colorimetric, the default,
    /// is kept as `None`.
    pub fn set_output_intent(&mut self, intent: seiza_compose::space::Intent) {
        self.output_intent = (intent != seiza_compose::space::Intent::Relative).then_some(intent);
    }

    /// How a color outside the picture's output space is brought inside it
    /// in an exported file.
    pub fn output_intent(&self) -> seiza_compose::space::Intent {
        self.output_intent.unwrap_or_default()
    }

    /// The colors an exported file of the picture has, for the canvas to
    /// show before the file is written.
    pub fn proof(&self) -> seiza_compose::space::Proof {
        seiza_compose::space::Proof {
            space: self.output_space(),
            intent: self.output_intent(),
        }
    }

    /// Sets what the finished picture does with values above its peak:
    /// a roll-off from `knee`, held to the knee control's range, or a clip
    /// at the peak with `None`.
    pub fn set_roll_off(&mut self, knee: Option<f32>) {
        let (_, _, low, high) = ROLL_OFF_KNEE;
        self.roll_off = knee
            .filter(|knee| knee.is_finite())
            .map(|knee| knee.clamp(low, high));
    }

    /// Sets the numbers of the mask by brightness that limits the layer or
    /// the step `of`: each of `from`, `to` and `softness` that is given,
    /// held to its control's range. `to` at or above the top of its slider
    /// selects up to the brightest. Refused when `of` has no such mask.
    pub fn set_range_mask(
        &mut self,
        of: Uuid,
        from: Option<f64>,
        to: Option<f64>,
        softness: Option<f64>,
    ) -> Result<(), StudioError> {
        let is_layer = self.layers().iter().any(|layer| layer.id == of);
        // From and To are brightnesses of the picture, which in an HDR
        // picture go up to its peak above white.
        let peak = self.peak();
        let mask = if is_layer {
            self.layer_mut(of).map(|layer| &mut layer.mask)
        } else {
            self.step_mask_mut(of)
        };
        let Some(Some(MaskRecord::Range { low, high, feather })) = mask else {
            return Err(refused(
                "This layer or step has no mask by brightness. Add one in PSF Studio.",
            ));
        };
        if let Some(from) = from {
            *low = (number(from, "From")? as f32).clamp(0.0, peak);
        }
        if let Some(to) = to {
            let to = number(to, "To")? as f32;
            *high = if to >= RANGE_TOP_POSITION * peak {
                RANGE_BRIGHTEST
            } else {
                to.clamp(0.0, peak)
            };
        }
        if let Some(softness) = softness {
            *feather =
                number(softness, "Softness")?.clamp(0.0, f64::from(RANGE_MAX_FEATHER)) as f32;
        }
        Ok(())
    }

    /// Applies one command. On a refusal the document may be part changed:
    /// [`apply_edits`] works on a copy.
    fn apply_edit(&mut self, command: EditCommand) -> Result<EditCommand, StudioError> {
        let no_step = |step: Uuid| refused(format!("The picture has no step {step}."));
        let no_layer = |layer: Uuid| refused(format!("The picture has no layer {layer}."));
        match &command {
            EditCommand::SetStepSetting { step, path, value } => {
                let Some((_, record)) = self.step(*step) else {
                    return Err(no_step(*step));
                };
                let StepKind::Operation {
                    operation,
                    settings,
                    ..
                } = &record.kind
                else {
                    return Err(refused("Healing is edited in PSF Studio."));
                };
                let changed = set_control(
                    operation,
                    settings,
                    path,
                    value,
                    &self.control_context(*step),
                )?;
                if operation == super::step_operations::PIXEL_MATH {
                    // The expressions the step would run name only what
                    // this picture has.
                    self.check_pixel_math(&changed)
                        .map_err(|reason| StudioError::Step {
                            step: operation.clone(),
                            reason,
                        })?;
                }
                self.set_step_settings(*step, changed);
            }
            EditCommand::SetStepEnabled { step, enabled } => {
                if !self.set_step_enabled(*step, *enabled) {
                    return Err(no_step(*step));
                }
            }
            EditCommand::SetStepOpacity { step, opacity } => {
                let opacity = number(*opacity, "Opacity")?;
                let Some((stage, _)) = self.step(*step) else {
                    return Err(no_step(*step));
                };
                // A step of an input is applied in full.
                if stage != StageKind::Combine {
                    return Err(refused(
                        "A step of an input has no opacity: it is applied in full.",
                    ));
                }
                self.set_step_opacity(*step, opacity as f32);
            }
            EditCommand::SetLayerEnabled { layer, enabled } => {
                self.layer_mut(*layer)
                    .ok_or_else(|| no_layer(*layer))?
                    .visible = *enabled;
            }
            EditCommand::SetLayerOpacity { layer, opacity } => {
                let opacity = number(*opacity, "Opacity")?.clamp(0.0, 1.0);
                self.layer_mut(*layer)
                    .ok_or_else(|| no_layer(*layer))?
                    .opacity = opacity as f32;
            }
            EditCommand::SetLayerBlend { layer, blend } => {
                let blend = BlendMode::from_str(blend).map_err(|_| {
                    let modes: Vec<String> =
                        BlendMode::ALL.iter().map(BlendMode::to_string).collect();
                    refused(format!(
                        "`{blend}` is not a blend mode. The blend modes are: {}.",
                        modes.join(", ")
                    ))
                })?;
                if !self.set_layer_blend(*layer, blend) {
                    return Err(no_layer(*layer));
                }
            }
            EditCommand::AddPictureStep {
                operation,
                step,
                layer,
            } => {
                let Some((name, accepts)) = web_picture_steps()
                    .into_iter()
                    .find(|(name, _)| name == operation)
                else {
                    let names: Vec<&str> = web_picture_steps()
                        .into_iter()
                        .map(|(name, _)| name)
                        .collect();
                    return Err(refused(format!(
                        "`{operation}` is not a step PSF Guard adds to a picture. It adds: {}. Add any other step in PSF Studio.",
                        names.join(", ")
                    )));
                };
                let (step, layer) = (
                    step.unwrap_or_else(Uuid::new_v4),
                    layer.unwrap_or_else(Uuid::new_v4),
                );
                // A row is found by its id, whatever it is a row of: a
                // step's, a layer's and a mask's ids are all different.
                let taken = |id: Uuid| {
                    self.step(id).is_some()
                        || self.layers().iter().any(|other| other.id == id)
                        || self.mask(id).is_some()
                };
                if taken(step) || taken(layer) || step == layer {
                    return Err(refused(
                        "The picture already has a step, a layer or a mask with this id.",
                    ));
                }
                let mut record = StepRecord::new(StepKind::Operation {
                    operation: name.to_string(),
                    accepts,
                    settings: starting_settings(name),
                });
                record.id = step;
                let added = self.add_picture_step(record);
                if let Some(record) = self.layer_mut(added) {
                    record.id = layer;
                }
                return Ok(EditCommand::AddPictureStep {
                    operation: name.to_string(),
                    step: Some(step),
                    layer: Some(layer),
                });
            }
            EditCommand::RemovePictureStep { step } => {
                let Some((_, record)) = self.step(*step) else {
                    return Err(no_step(*step));
                };
                let of_picture = self.layer_of_adjustment(*step).is_some();
                let name = record.kind.name().to_string();
                if !of_picture {
                    return Err(refused(format!(
                        "{name} is a step of an input or of one layer. Remove it in PSF Studio."
                    )));
                }
                if !web_picture_steps()
                    .iter()
                    .any(|(addable, _)| *addable == name)
                {
                    return Err(refused(format!(
                        "PSF Guard does not remove a {name} step. Remove it in PSF Studio."
                    )));
                }
                self.remove_step(*step);
            }
            EditCommand::SetHdr { on } => {
                if *on != self.headroom.is_some() {
                    self.set_headroom(on.then_some(DEFAULT_HEADROOM));
                }
            }
            EditCommand::SetHeadroom { stops } => {
                let stops = number(*stops, "Headroom")?;
                if self.headroom.is_none() {
                    return Err(refused(
                        "The picture is not HDR, so it has no headroom. Turn on HDR first.",
                    ));
                }
                self.set_headroom(Some(stops as f32));
            }
            EditCommand::SetKnee { knee } => {
                let knee = number(*knee, "Knee")?;
                if self.headroom.is_none() {
                    return Err(refused(
                        "The picture is not HDR, so its knee changes nothing. Turn on HDR first.",
                    ));
                }
                self.set_hdr_knee(knee as f32);
            }
            EditCommand::ChooseRecipe { name } => {
                let inputs = self.inputs();
                let fitting = self.recipes_for(&inputs);
                let partial = self.partial_recipes_for(&inputs);
                if let Some(recipe) = fitting.iter().find(|recipe| recipe.name == name) {
                    self.use_recipe(recipe, &inputs);
                } else if let Some(recipe) = partial.iter().find(|recipe| recipe.name == name) {
                    if self.use_partial_recipe(recipe, &inputs).is_empty() {
                        return Err(refused(format!(
                            "The picture already has what `{name}` adds, so it changes nothing."
                        )));
                    }
                } else {
                    let names: Vec<&str> = fitting
                        .iter()
                        .map(|recipe| recipe.name)
                        .chain(partial.iter().map(|recipe| recipe.name))
                        .collect();
                    return Err(refused(format!(
                        "No recipe `{name}` fits this picture's inputs. These do: {}.",
                        names.join(", ")
                    )));
                }
                // PSF Studio adds a star removal tool to each input a
                // recipe shows the stars of, and runs it.
                if self.shows_inputs_no_tool_has_made() {
                    return Err(refused(format!(
                        "The recipe `{name}` shows the stars a star removal tool takes out, and this picture has not had them taken out. Choose the recipe in PSF Studio, which adds the tool and runs it."
                    )));
                }
            }
            EditCommand::ChoosePalette { name } => {
                let inputs = self.inputs();
                let fitting = palettes_for(&inputs);
                let Some(palette) = fitting.iter().find(|palette| palette.name == name) else {
                    let names: Vec<&str> = fitting.iter().map(|palette| palette.name).collect();
                    return Err(refused(format!(
                        "No palette `{name}` fits this picture's inputs. These do: {}.",
                        names.join(", ")
                    )));
                };
                // A slot the new palette shares keeps its input.
                let kept: BTreeMap<String, String> = self
                    .palette_in(None)
                    .map(|used| used.inputs.clone())
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|(slot, _)| palette.slots().contains(&slot.as_str()))
                    .collect();
                self.apply_palette_in(None, palette, &kept);
            }
            EditCommand::SetRangeMask {
                of,
                from,
                to,
                softness,
            } => self.set_range_mask(*of, *from, *to, *softness)?,
            EditCommand::UsePixelMathTemplate { step, name } => {
                if !self
                    .pixel_math_templates()
                    .iter()
                    .any(|template| template.name == name)
                {
                    let names: Vec<&str> = self
                        .pixel_math_templates()
                        .iter()
                        .map(|template| template.name)
                        .collect();
                    return Err(refused(format!(
                        "No pixel math template `{name}` fits this picture's inputs. These do: {}.",
                        names.join(", ")
                    )));
                }
                self.use_pixel_math_template(*step, name).map_err(refused)?;
            }
        }
        Ok(command)
    }

    /// The document's inputs that are not the stars or a line taken out of
    /// another input: what a recipe and a palette are chosen for.
    pub fn inputs(&self) -> Vec<String> {
        self.channels()
            .into_iter()
            .filter(|channel| channel.is_stack())
            .collect()
    }

    /// Whether a layer shows an input a tool makes, such as the stars of
    /// one stack, that the picture does not have yet. PSF Studio adds the
    /// tool and runs it; a page that cannot run tools refuses the change.
    pub fn shows_inputs_no_tool_has_made(&self) -> bool {
        let channels = self.channels();
        self.layers().iter().any(|layer| {
            matches!(&layer.source, LayerSource::Band { band }
                if !band.is_stack() && !channels.contains(band))
        })
    }
}

/// `document` after `commands`, in order, and the commands as they were
/// applied: a command that adds a step has the ids it made. When a command
/// is refused nothing is changed, and the error says which command and
/// why.
pub fn apply_edits(
    document: &Document,
    commands: Vec<EditCommand>,
) -> Result<(Document, Vec<EditCommand>), StudioError> {
    let mut edited = document.clone();
    let mut applied = Vec::with_capacity(commands.len());
    for command in commands {
        applied.push(edited.apply_edit(command)?);
    }
    Ok((edited, applied))
}
