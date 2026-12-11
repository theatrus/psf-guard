//! Partial recipes: one setup added to a picture as it is, or some of its
//! steps changed.
//!
//! A [`Recipe`](super::Recipe) makes the picture's parts again. A partial
//! recipe changes only what it is for, and every other part, layer and
//! step stays: the picture's luminance becomes a super luminance, its
//! stars become the stars of red, green and blue, its first stretches
//! become Masked.
//!
//! [`Document::use_partial_recipe`] returns each change it made as a
//! sentence. [`Document::partial_recipe_changes`] makes the same changes
//! to a copy of the document and returns the same sentences, so the
//! changes a person reads before agreeing are the changes that follow.

use uuid::Uuid;

use super::document::{
    BlendMode, Document, LayerRecord, LayerSource, StageKind, StepKind, StepRecord,
};
use super::flow::{flow_operations, stars_channel};
use super::recipe::{
    masked_stretch_inputs, narrowband, star_band, PartKind, COLOR, LINES, LINE_LUMINANCE_OPACITY,
    LUMINANCE, LUMINANCE_LINE, MASKED_RECIPE_BACKGROUND, STAR_LINES,
};
use super::second_stretch::SECOND_STRETCH_BACKGROUND;
use super::InputName;

/// What a partial recipe changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartialChange {
    /// The picture's luminance becomes the input a part of this kind
    /// shows. A picture that has a luminance part keeps the part, with its
    /// place, mask and steps, and the part shows the new input. A picture
    /// with none gets the part, above its color.
    Luminance(PartKind),
    /// The picture's stars become a part of this kind, over its other
    /// parts. The parts that showed stars before are removed.
    Stars(PartKind),
    /// The narrowband lines are screened over the color picture, beneath
    /// its luminance.
    Lines,
    /// The first Stretch steps of luminance, red, green and blue become
    /// Masked, and a Curves layer goes on top of the picture.
    MaskedStretches,
    /// The picture's luminance gets a second stretch, shown only in the
    /// bright core ([`Document::add_core_stretch`]).
    CoreStretch,
    /// The parts that show stars in color get a Color mixer step that
    /// takes the color out of purple and magenta, which are fringes on
    /// stars and not the color of any.
    StarFringes,
}

/// The saturation of each color a Color mixer step for star fringes
/// starts with. Some stars are blue, so blue loses a little of its color.
const FRINGE_SATURATION: [(&str, f64); 3] = [
    ("blue_saturation", -0.2),
    ("purple_saturation", -0.8),
    ("magenta_saturation", -0.8),
];

/// One setup to add to a picture, or one set of steps to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartialRecipe {
    pub name: &'static str,
    /// What the partial recipe does, in plain words.
    pub help: &'static str,
    pub change: PartialChange,
}

/// One change a partial recipe makes to a picture, as a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeChange {
    pub text: String,
    /// Whether the change takes something away from the picture or
    /// overwrites it: a part removed, a layer that shows another input, a
    /// step whose settings are replaced. A change that only adds is not
    /// one.
    pub replaces: bool,
}

impl RecipeChange {
    fn adds(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            replaces: false,
        }
    }

    fn replaces(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            replaces: true,
        }
    }
}

pub const PARTIAL_RECIPES: [PartialRecipe; 12] = [
    PartialRecipe {
        name: "Super luminance",
        help: "Adds your luminance, red, green and blue stacks together and uses the sum as the picture's luminance. The sum has less noise than the luminance stack alone.",
        change: PartialChange::Luminance(PartKind::SuperLuminance),
    },
    PartialRecipe {
        name: "Luminance",
        help: "Uses your luminance stack by itself as the picture's luminance.",
        change: PartialChange::Luminance(PartKind::Luminance),
    },
    PartialRecipe {
        name: "Synthetic luminance from RGB",
        help: "Adds red, green and blue together and uses the sum as the picture's luminance. You can then sharpen and denoise the brightness apart from the color. For a picture with no luminance stack.",
        change: PartialChange::Luminance(PartKind::ColorSumLuminance),
    },
    PartialRecipe {
        name: "Synthetic luminance",
        help: "Adds Ha, OIII and SII together and uses the sum for most of the picture's brightness and detail. Gas that shines through one filter alone stays bright.",
        change: PartialChange::Luminance(PartKind::LineSumLuminance),
    },
    PartialRecipe {
        name: "Hydrogen as luminance",
        help: "Uses hydrogen, usually the cleanest line, for most of the picture's brightness and detail.",
        change: PartialChange::Luminance(PartKind::LineLuminance),
    },
    PartialRecipe {
        name: "RGB stars",
        help: "Shows the stars in their true colors from red, green and blue, on layers of their own over the picture.",
        change: PartialChange::Stars(PartKind::ColorStars),
    },
    PartialRecipe {
        name: "Stars from Ha and OIII",
        help: "Shows the stars in color on layers of their own over the picture: red from hydrogen, blue from oxygen. For a picture with no red, green and blue stacks.",
        change: PartialChange::Stars(PartKind::LineStars),
    },
    PartialRecipe {
        name: "Stars on a layer of their own",
        help: "Takes the stars out of the picture and puts the stars of one input back on top, in white, so you can adjust them separately.",
        change: PartialChange::Stars(PartKind::Stars),
    },
    PartialRecipe {
        name: "Emission lines",
        help: "Adds your narrowband stacks over the color picture, each filter in its own color.",
        change: PartialChange::Lines,
    },
    PartialRecipe {
        name: "Masked stretch with a Curves layer",
        help: "Holds bright stars and cores below white, so they keep color and detail. A Curves layer adds contrast.",
        change: PartialChange::MaskedStretches,
    },
    PartialRecipe {
        name: "Second stretch for a bright core",
        help: "Stretches the luminance a second time, more gently, and shows that stretch only in the bright core, through a soft mask. A galaxy's core or the middle of a bright nebula keeps the detail that one stretch turns white. The rest of the picture does not change.",
        change: PartialChange::CoreStretch,
    },
    PartialRecipe {
        name: "Less color fringing on stars",
        help: "Takes the purple and magenta out of the stars. Lenses and some telescopes put fringes of those colors around bright stars. The rest of the picture keeps its colors.",
        change: PartialChange::StarFringes,
    },
];

/// The input a luminance part of `kind` shows, in a picture's first set of
/// stacks. `None` for a part that is not the picture's luminance.
fn luminance_input(kind: PartKind) -> Option<String> {
    match kind {
        PartKind::Luminance => Some(LUMINANCE.to_string()),
        PartKind::LineLuminance => Some(LUMINANCE_LINE.to_string()),
        PartKind::LineSumLuminance | PartKind::SuperLuminance | PartKind::ColorSumLuminance => {
            kind.sum()
        }
        _ => None,
    }
}

/// The kinds of part that are a picture's luminance.
const LUMINANCE_KINDS: [PartKind; 5] = [
    PartKind::Luminance,
    PartKind::LineLuminance,
    PartKind::LineSumLuminance,
    PartKind::SuperLuminance,
    PartKind::ColorSumLuminance,
];

/// The opacity a luminance part of `kind` starts with.
fn luminance_opacity(kind: PartKind) -> f32 {
    match kind {
        PartKind::LineLuminance | PartKind::LineSumLuminance => LINE_LUMINANCE_OPACITY,
        _ => 1.0,
    }
}

/// The stars a stars part of `kind` shows, made from `inputs`.
fn stars_shown(kind: PartKind, inputs: &[String]) -> Vec<String> {
    match kind {
        PartKind::ColorStars => COLOR.iter().map(|name| stars_channel(name)).collect(),
        PartKind::LineStars => STAR_LINES.iter().map(|name| stars_channel(name)).collect(),
        PartKind::Stars => narrowband(inputs)
            .into_iter()
            .next()
            .or_else(|| inputs.first().cloned())
            .map(|first| vec![stars_channel(&first)])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// `names` as a person reads a list: "L", "L and R", "L, R and G".
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn percent(opacity: f32) -> String {
    format!("{:.0}%", opacity * 100.0)
}

impl Document {
    /// The bands the layers directly in `group` show, bottom first.
    fn bands_in(&self, group: Uuid) -> Vec<&str> {
        self.group_members(group)
            .filter_map(|layer| match &layer.source {
                LayerSource::Band { band } => Some(band.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The groups in no group, bottom first, each with its place in the
    /// stack.
    fn top_parts(&self) -> impl Iterator<Item = (usize, &LayerRecord)> {
        self.layers()
            .iter()
            .enumerate()
            .filter(|(_, layer)| layer.source == LayerSource::Group && layer.group.is_none())
    }

    /// The picture's luminance part: the topmost group in no group that
    /// has the luminance blend and one layer that shows an input. A layer
    /// that is a second stretch of that input, for a bright core, is not
    /// counted ([`LayerRecord::before_stretch`]). Returns the group, that
    /// layer and the input.
    pub(super) fn luminance_part(&self) -> Option<(Uuid, Uuid, String)> {
        let parts: Vec<&LayerRecord> = self.top_parts().map(|(_, part)| part).collect();
        parts.into_iter().rev().find_map(|part| {
            if part.blend != BlendMode::Luminance {
                return None;
            }
            let mut shown = self
                .group_members(part.id)
                .filter(|layer| !layer.before_stretch)
                .filter_map(|layer| match &layer.source {
                    LayerSource::Band { band } => Some((layer.id, band.clone())),
                    _ => None,
                });
            let (layer, band) = shown.next()?;
            shown.next().is_none().then_some((part.id, layer, band))
        })
    }

    /// The parts that show stars and nothing else: the groups in no group
    /// whose layers that show an input all show the stars taken out of
    /// one.
    fn stars_parts(&self) -> Vec<Uuid> {
        self.top_parts()
            .filter(|(_, part)| {
                let bands = self.bands_in(part.id);
                !bands.is_empty() && bands.iter().all(|band| band.is_stars())
            })
            .map(|(_, part)| part.id)
            .collect()
    }

    /// The parts of stars ([`Self::stars_parts`]) that show them in color.
    fn color_stars_parts(&self) -> Vec<Uuid> {
        let mut parts = self.stars_parts();
        parts.retain(|part| self.bands_in(*part).len() > 1);
        parts
    }

    /// The parts that show stars in color and have no Color mixer step of
    /// their own.
    fn parts_with_fringes(&self) -> Vec<Uuid> {
        let mut parts = self.color_stars_parts();
        parts.retain(|part| {
            !self.layers().iter().any(|layer| {
                layer.id == *part
                    && layer.steps.iter().any(|step| {
                        step.kind.name() == super::step_operations::COLOR_MIXER && step.enabled
                    })
            })
        });
        parts
    }

    /// The part that shows narrowband lines over a color picture: a
    /// screened group in no group whose layers show narrowband stacks, or
    /// those lines with their continuum subtracted.
    fn lines_part(&self) -> Option<Uuid> {
        self.top_parts()
            .find(|(_, part)| {
                let bands = self.bands_in(part.id);
                part.blend == BlendMode::Screen
                    && part.palette.is_none()
                    && !bands.is_empty()
                    && bands.iter().all(|band| {
                        (band.is_stack() || band.is_line())
                            && LINES.iter().any(|(line, _)| *line == band.stack())
                    })
            })
            .map(|(_, part)| part.id)
    }

    /// Whether a part of the picture shows red, green and blue.
    fn shows_color(&self) -> bool {
        self.top_parts().any(|(_, part)| {
            let bands = self.bands_in(part.id);
            COLOR.iter().all(|name| bands.contains(name))
        })
    }

    /// Whether the picture has the sum `sum` as an input.
    fn has_sum(&self, sum: &str) -> bool {
        self.stages()
            .iter()
            .flat_map(|stage| stage.steps.iter())
            .any(|step| step.band.as_deref() == Some(sum))
    }

    /// Whether a layer shows `input`, or a mask is computed from it.
    fn uses_input(&self, input: &str) -> bool {
        self.layers()
            .iter()
            .any(|layer| matches!(&layer.source, LayerSource::Band { band } if band == input))
            || self
                .masks()
                .iter()
                .any(|mask| mask.inputs.iter().any(|read| read == input))
    }

    /// The place right above the topmost part that is neither `moved` nor
    /// a part of stars, with that part's name. `None` when the picture has
    /// no such part.
    fn place_above_the_picture(&self, moved: Uuid) -> Option<(usize, String)> {
        let stars = self.stars_parts();
        self.top_parts()
            .filter(|(_, part)| part.id != moved && !stars.contains(&part.id))
            .last()
            .map(|(at, part)| (at + 1, part.name.clone()))
    }

    /// The first Stretch step of `input`, with its settings.
    fn first_stretch(&self, input: &str) -> Option<(Uuid, serde_json::Value)> {
        self.stage(StageKind::Stretch)
            .steps
            .iter()
            .find(|step| {
                step.kind.name() == flow_operations::STRETCH && step.band.as_deref() == Some(input)
            })
            .and_then(|step| match &step.kind {
                StepKind::Operation { settings, .. } => Some((step.id, settings.clone())),
                _ => None,
            })
    }

    /// Whether this picture can take `recipe`: its inputs fill what the
    /// partial recipe adds, and the picture has what it adds to.
    pub fn partial_recipe_fits(&self, recipe: &PartialRecipe, inputs: &[String]) -> bool {
        match recipe.change {
            PartialChange::Luminance(kind) => {
                self.part_fits(kind, inputs)
                    && match kind {
                        // Hydrogen, or the sum of the lines, is the
                        // luminance of a narrowband picture.
                        PartKind::LineLuminance | PartKind::LineSumLuminance => {
                            self.has_nebula_part()
                        }
                        _ => self.shows_color(),
                    }
            }
            PartialChange::Stars(kind) => {
                self.part_fits(kind, inputs) && self.top_parts().next().is_some()
            }
            PartialChange::Lines => self.part_fits(PartKind::Lines, inputs) && self.shows_color(),
            PartialChange::MaskedStretches => {
                self.shows_color()
                    && masked_stretch_inputs()
                        .iter()
                        .any(|input| self.first_stretch(input).is_some())
            }
            PartialChange::CoreStretch => self.core_stretch_place().is_some(),
            PartialChange::StarFringes => !self.color_stars_parts().is_empty(),
        }
    }

    /// The partial recipes this picture can take, in the order of
    /// [`PARTIAL_RECIPES`].
    pub fn partial_recipes_for(&self, inputs: &[String]) -> Vec<&'static PartialRecipe> {
        PARTIAL_RECIPES
            .iter()
            .filter(|recipe| self.partial_recipe_fits(recipe, inputs))
            .collect()
    }

    /// Whether the picture already has what `recipe` makes, so that using
    /// it would change nothing.
    pub fn has_partial_recipe(&self, recipe: &PartialRecipe, inputs: &[String]) -> bool {
        match recipe.change {
            PartialChange::Luminance(kind) => {
                let wanted = luminance_input(kind);
                self.luminance_part()
                    .is_some_and(|(_, _, shown)| Some(shown) == wanted)
            }
            PartialChange::Stars(kind) => self.stars_part_of(kind, inputs).is_some(),
            PartialChange::Lines => self.lines_part().is_some(),
            PartialChange::MaskedStretches => {
                self.has_curves_on_top()
                    && masked_stretch_inputs().iter().all(|input| {
                        self.first_stretch(input)
                            .is_none_or(|(_, settings)| settings["model"]["type"] == "masked")
                    })
            }
            PartialChange::CoreStretch => self.has_core_stretch(),
            PartialChange::StarFringes => self.parts_with_fringes().is_empty(),
        }
    }

    /// The part that shows the stars a stars part of `kind` shows.
    fn stars_part_of(&self, kind: PartKind, inputs: &[String]) -> Option<Uuid> {
        let wanted = stars_shown(kind, inputs);
        self.stars_parts().into_iter().find(|part| {
            let bands = self.bands_in(*part);
            match kind {
                // The stars of any one input, in white.
                PartKind::Stars => bands.len() == 1,
                _ => {
                    bands.len() == wanted.len()
                        && wanted.iter().all(|stars| bands.contains(&stars.as_str()))
                }
            }
        })
    }

    /// What `recipe` would change in this picture, in the order the
    /// changes are made. Empty when the picture cannot take the partial
    /// recipe or already has what it makes.
    pub fn partial_recipe_changes(
        &self,
        recipe: &PartialRecipe,
        inputs: &[String],
    ) -> Vec<RecipeChange> {
        self.clone().use_partial_recipe(recipe, inputs)
    }

    /// Makes the changes of `recipe` and returns them, in the order they
    /// were made. Nothing changes, and the list is empty, when the picture
    /// cannot take the partial recipe or already has what it makes.
    pub fn use_partial_recipe(
        &mut self,
        recipe: &PartialRecipe,
        inputs: &[String],
    ) -> Vec<RecipeChange> {
        if !self.partial_recipe_fits(recipe, inputs) || self.has_partial_recipe(recipe, inputs) {
            return Vec::new();
        }
        match recipe.change {
            PartialChange::Luminance(kind) => self.use_luminance(kind, inputs),
            PartialChange::Stars(kind) => self.use_stars(kind, inputs),
            PartialChange::Lines => self.add_lines(inputs),
            PartialChange::MaskedStretches => self.mask_stretches(),
            PartialChange::CoreStretch => self.stretch_core(),
            PartialChange::StarFringes => self.mix_out_fringes(),
        }
    }

    /// Makes the input a luminance part of `kind` shows the picture's
    /// luminance.
    fn use_luminance(&mut self, kind: PartKind, inputs: &[String]) -> Vec<RecipeChange> {
        let mut changes = Vec::new();
        let Some(wanted) = luminance_input(kind) else {
            return changes;
        };
        let now = self.luminance_part();
        // The sum, with its steps, when the picture lacks it.
        let new_sum = kind.sum().filter(|sum| !self.has_sum(sum));
        if let Some(sum) = &new_sum {
            if self.add_sum(sum).is_none() {
                return changes;
            }
            changes.push(RecipeChange::adds(format!(
                "Adds the input {}, with a Weighted sum step and a Stretch step. The input is made right after the change, and the part that shows it is empty until then.",
                self.input_label(sum)
            )));
        }
        let Some((part, layer, old)) = now else {
            let Some(part) = self.add_part_with(kind, inputs, None) else {
                return changes;
            };
            let above = self.place_above_the_picture(part);
            if let Some((at, _)) = &above {
                self.place_layer(part, *at, None);
            }
            changes.push(RecipeChange::adds(match above {
                Some((_, beneath)) => format!(
                    "Adds the part {} above the part {beneath}. It sets the lightness of the layers beneath it.",
                    kind.label()
                ),
                None => format!(
                    "Adds the part {}. It sets the lightness of the layers beneath it.",
                    kind.label()
                ),
            }));
            return changes;
        };

        // The sum has the brightness of the stack it is named for. When
        // the part showed that stack, the new sum starts with that stack's
        // stretch, so the picture keeps its brightness.
        if let Some(sum) = &new_sum
            && sum.made_from() == Some(old.as_str())
            && let Some((_, settings)) = self.first_stretch(&old)
            && let Some((step, started)) = self.first_stretch(sum)
            && started != settings
        {
            self.set_step_settings(step, settings);
            changes.push(RecipeChange::adds(format!(
                "The Stretch step of {} starts with the settings of the Stretch step of {}.",
                self.input_label(sum),
                self.input_label(&old)
            )));
        }

        // The part keeps its place, blend, mask and steps, and shows the
        // new input.
        let old_kind = LUMINANCE_KINDS
            .into_iter()
            .find(|known| luminance_input(*known).as_deref() == Some(old.as_str()));
        let (old_label, new_label) = (self.input_label(&old), self.input_label(&wanted));
        let part_name = self
            .layers()
            .iter()
            .find(|known| known.id == part)
            .map(|known| known.name.clone())
            .unwrap_or_default();
        if let Some(shown) = self.layers().iter().find(|known| known.id == layer) {
            let (color, blend) = (shown.color.unwrap_or([1.0; 3]), shown.blend);
            let named_for_input = shown.name == self.input_layer_name(&old, color, blend);
            let name = self.input_layer_name(&wanted, color, blend);
            if let Some(shown) = self.layer_mut(layer) {
                shown.source = LayerSource::Band {
                    band: wanted.clone(),
                };
                if named_for_input {
                    shown.name = name;
                }
            }
        }
        let mut swap = format!("The part {part_name} shows {new_label} in place of {old_label}.");
        if let Some(group) = self.layer_mut(part) {
            // A part that has the name and the opacity its kind starts
            // with takes the new kind's; one a person named or set keeps
            // what it has.
            if old_kind.is_some_and(|old_kind| group.name == old_kind.label())
                && group.name != kind.label()
            {
                group.name = kind.label().to_string();
                swap.push_str(&format!(" The part is renamed {}.", kind.label()));
            }
            let opacity = luminance_opacity(kind);
            if old_kind.is_some_and(|old_kind| group.opacity == luminance_opacity(old_kind))
                && group.opacity != opacity
            {
                swap.push_str(&format!(
                    " Its opacity changes from {} to {}.",
                    percent(group.opacity),
                    percent(opacity)
                ));
                group.opacity = opacity;
            }
        }
        swap.push_str(" Its place, mask and steps stay.");
        changes.push(RecipeChange::replaces(swap));
        // A second stretch of the old input, for a bright core, follows.
        let moved = self.move_core_stretches(part, &old, &wanted);
        if !moved.is_empty() {
            changes.push(RecipeChange::replaces(format!(
                "The layer {} and its mask show {new_label} in place of {old_label}. Click Match at the edge on that layer afterwards, because the brightness where the mask fades out may have changed.",
                listed(&moved)
            )));
        }

        // A sum that nothing reads any more goes, with its steps.
        if old.is_sum() && !self.uses_input(&old) && self.remove_sum(&old) {
            changes.push(RecipeChange::replaces(format!(
                "Removes the input {old_label} and its steps, because no layer shows it."
            )));
        } else if !self.uses_input(&old) {
            changes.push(RecipeChange::adds(format!(
                "{old_label} stays an input with its steps. No layer shows it by itself."
            )));
        }
        changes
    }

    /// Makes a part of `kind` the picture's stars.
    fn use_stars(&mut self, kind: PartKind, inputs: &[String]) -> Vec<RecipeChange> {
        let mut changes = Vec::new();
        // The parts that showed stars before go, with their layers.
        for part in self.stars_parts() {
            let name = self
                .layers()
                .iter()
                .find(|known| known.id == part)
                .map(|known| known.name.clone())
                .unwrap_or_default();
            if self.remove_part(part) {
                changes.push(RecipeChange::replaces(format!(
                    "Removes the part {name} with its layers."
                )));
            }
        }
        // The stars a Star removal step put back after the stretch are
        // hidden: the new part shows the picture's stars.
        let put_back: Vec<(Uuid, String)> = self
            .layers()
            .iter()
            .filter(|layer| {
                layer.visible
                    && matches!(layer.source, LayerSource::Step { step, .. }
                    if self.step(step).is_some_and(|(_, step)| {
                        step.kind.name() == flow_operations::STAR_REMOVAL
                    }))
            })
            .map(|layer| (layer.id, layer.name.clone()))
            .collect();
        for (layer, name) in put_back {
            if let Some(layer) = self.layer_mut(layer) {
                layer.visible = false;
            }
            changes.push(RecipeChange::replaces(format!(
                "Hides the layer {name}, which shows the stars a Star removal step took out after the stretch."
            )));
        }
        let Some(part) = self.add_part_with(kind, inputs, None) else {
            return changes;
        };
        // Above every other part, and beneath the adjustment layers that
        // are above them.
        let above = self
            .top_parts()
            .filter(|(_, known)| known.id != part)
            .last()
            .map(|(at, known)| (at + 1, known.name.clone()));
        if let Some((at, _)) = &above {
            self.place_layer(part, *at, None);
        }
        let shown = stars_shown(kind, inputs);
        let labels: Vec<String> = shown
            .iter()
            .map(|stars| self.input_label(stars.stack()))
            .collect();
        changes.push(RecipeChange::adds(match above {
            Some((_, beneath)) => format!(
                "Adds the part {} above the part {beneath}. It shows the stars of {}.",
                kind.label(),
                listed(&labels)
            ),
            None => format!(
                "Adds the part {}. It shows the stars of {}.",
                kind.label(),
                listed(&labels)
            ),
        }));
        // A Star stretch whose stars no layer shows any more goes.
        let band = shown.first().map(|stars| star_band(stars.stack()));
        let shown_now: Vec<String> = self
            .layers()
            .iter()
            .filter_map(|layer| match &layer.source {
                LayerSource::Band { band } if band.is_stars() => Some(band.clone()),
                _ => None,
            })
            .collect();
        let unused: Vec<(Uuid, String)> = self
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .filter(|step| step.kind.name() == flow_operations::STAR_STRETCH)
            .filter_map(|step| Some((step.id, step.band.clone()?)))
            .filter(|(_, of)| {
                !shown_now.iter().any(|stars| {
                    stars == of
                        || super::input_group_of(stars).is_some_and(|(group, _)| group == *of)
                })
            })
            .collect();
        for (step, of) in unused {
            // The inputs whose stars the step stretched: those of its
            // group that the picture has, or its one input.
            let stretched: Vec<String> = super::input_group_members(&of)
                .unwrap_or_else(|| vec![of.clone()])
                .iter()
                .map(|stars| stars.stack().to_string())
                .filter(|input| inputs.contains(input))
                .map(|input| self.input_label(&input))
                .collect();
            if self.remove_step(step).is_some() {
                changes.push(RecipeChange::replaces(format!(
                    "Removes the Star stretch step for the stars of {}, because no layer shows those stars.",
                    listed(&stretched)
                )));
            }
        }
        let has_star_stretch = band.is_some_and(|band| {
            self.stage(StageKind::Stretch).steps.iter().any(|step| {
                step.kind.name() == flow_operations::STAR_STRETCH
                    && step.band.as_deref() == Some(band.as_str())
            })
        });
        if has_star_stretch && kind != PartKind::Stars {
            changes.push(RecipeChange::adds(
                "The stars have a Star stretch step of their own, which stretches them together so they keep their colors.",
            ));
        }
        // The stars are inputs once a star removal tool has made them.
        let channels = self.channels();
        if shown.iter().any(|stars| !channels.contains(stars)) {
            changes.push(RecipeChange::adds(format!(
                "The part is empty until a star removal tool has taken the stars out of {}.",
                listed(&labels)
            )));
        }
        changes
    }

    /// Adds the narrowband lines over the color picture.
    fn add_lines(&mut self, inputs: &[String]) -> Vec<RecipeChange> {
        let Some(part) = self.add_part_with(PartKind::Lines, inputs, None) else {
            return Vec::new();
        };
        // Beneath the luminance part, which sets the lightness of the
        // lines too; above the color when the picture has none.
        let beneath_luminance = self.luminance_part().and_then(|(luminance, _, _)| {
            let at = *self.block_of(luminance)?.start();
            let name = self.layers().iter().find(|known| known.id == luminance)?;
            Some((at, name.name.clone()))
        });
        let place = match beneath_luminance {
            Some((at, luminance)) => {
                self.place_layer(part, at, None);
                format!(" beneath the part {luminance}")
            }
            None => match self.place_above_the_picture(part) {
                Some((at, beneath)) => {
                    self.place_layer(part, at, None);
                    format!(" above the part {beneath}")
                }
                None => String::new(),
            },
        };
        let opacity = self
            .layers()
            .iter()
            .find(|known| known.id == part)
            .map_or(1.0, |known| known.opacity);
        let labels: Vec<String> = self
            .bands_in(part)
            .into_iter()
            .map(|band| self.input_label(band))
            .collect();
        vec![RecipeChange::adds(format!(
            "Adds the part {}{place}, at {} opacity. It adds {} over the color, each in its own color.",
            PartKind::Lines.label(),
            percent(opacity),
            listed(&labels)
        ))]
    }

    /// Gives the luminance a second stretch for a bright core.
    fn stretch_core(&mut self) -> Vec<RecipeChange> {
        let Some(added) = self.add_core_stretch() else {
            return Vec::new();
        };
        let name = |id: Uuid| {
            self.layers()
                .iter()
                .find(|known| known.id == id)
                .map(|known| known.name.clone())
                .unwrap_or_default()
        };
        let part = self
            .layers()
            .iter()
            .find(|known| known.id == added.layer)
            .and_then(|known| known.group)
            .map(name)
            .unwrap_or_default();
        let label = self.input_label(&added.input);
        let mask = self
            .mask(added.mask)
            .map(|mask| mask.name.clone())
            .unwrap_or_default();
        vec![
            RecipeChange::adds(format!(
                "Adds the layer {} to the part {part}, over the layer {}. It shows {label} before its Stretch steps, and has a Masked stretch of its own that holds bright areas below white.",
                name(added.layer),
                name(added.over)
            )),
            RecipeChange::adds(format!(
                "Adds the mask {mask}. It shows the new layer where the first stretch of {label} is near white, and fades out over a wide edge."
            )),
            RecipeChange::adds(format!(
                "The new stretch starts at a Background of {SECOND_STRETCH_BACKGROUND:.2}. Match at the edge, on the new layer, then sets the Background so that the two stretches are equally bright where the mask fades out."
            )),
        ]
    }

    /// Gives each part of stars in color a Color mixer step without purple
    /// and magenta.
    fn mix_out_fringes(&mut self) -> Vec<RecipeChange> {
        use super::step_operations::COLOR_MIXER;
        let mut changes = Vec::new();
        for part in self.parts_with_fringes() {
            let mut settings = super::starting_settings(COLOR_MIXER);
            for (control, saturation) in FRINGE_SATURATION {
                settings[control] = serde_json::json!(saturation);
            }
            let Some(group) = self.layer_mut(part) else {
                continue;
            };
            group.steps.push(StepRecord::new(StepKind::Operation {
                operation: COLOR_MIXER.to_string(),
                accepts: crate::image_steps::Accepts::Display,
                settings,
            }));
            changes.push(RecipeChange::adds(format!(
                "Adds a Color mixer step to the part {}. It takes most of the color out of purple and magenta, and a little out of blue.",
                group.name
            )));
        }
        changes
    }

    /// Makes the first stretches Masked under a Curves layer.
    fn mask_stretches(&mut self) -> Vec<RecipeChange> {
        let (stretched, curves) = self.use_masked_stretches();
        let mut changes = Vec::new();
        if !stretched.is_empty() {
            let labels: Vec<String> = stretched
                .iter()
                .map(|input| self.input_label(input))
                .collect();
            changes.push(RecipeChange::replaces(format!(
                "Replaces the first Stretch step of {} with a Masked stretch at a Background of {MASKED_RECIPE_BACKGROUND:.2}. The settings {} had are not kept.",
                listed(&labels),
                if stretched.len() == 1 {
                    "that step"
                } else {
                    "those steps"
                }
            )));
        }
        if curves {
            changes.push(RecipeChange::adds(
                "Adds a Curves layer on top of the picture, which darkens the sky and adds contrast.",
            ));
        }
        changes
    }
}
