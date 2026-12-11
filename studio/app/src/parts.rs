//! Parts of the picture, in the workspace.
//!
//! What goes where is answered in the tree and the inspector, not on a page
//! of its own, so a person sees what they are building while they set it
//! up. The tree shows each input with the parts it goes to; the Combine
//! heading has the Recipe and Add part menus; an input's controls add it to
//! any part; a part's controls hold its blend, palette, slots and layers.
//! A recipe or a part is a start, and nothing made from one is fixed.

use super::panes::{swatch, CONTROL};
use super::Studio;
use crate::studio_model::InputName;
use crate::studio_model::{
    palettes_for, stars_channel, BlendMode, Document, LayerRecord, PartKind, PartialRecipe, Row,
    PARTIAL_RECIPES,
};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, SharedString};
use std::collections::BTreeMap;
use uuid::Uuid;

fn id(text: String) -> SharedString {
    SharedString::from(text)
}

impl Studio {
    /// The document's inputs: its channels as prepared, without the
    /// states of one, such as its stars, that the store also holds.
    pub(super) fn inputs(&self) -> Vec<String> {
        self.document
            .channels()
            .into_iter()
            .filter(|channel| channel.is_stack())
            .collect()
    }

    /// What a layer can show: every input, and the stars of each input the
    /// store has stars for.
    pub(super) fn showable(&self) -> Vec<String> {
        let inputs = self.inputs();
        let stars = inputs
            .iter()
            .map(|input| stars_channel(input))
            .filter(|stars| self.band_info.names.contains(stars))
            .collect::<Vec<_>>();
        inputs.into_iter().chain(stars).collect()
    }

    /// A layer's or a group's blend mode, as a menu.
    pub(super) fn blend_menu(&self, layer: &LayerRecord, cx: &mut Context<Self>) -> gpui::Div {
        let layer_id = layer.id;
        let picks = BlendMode::ALL
            .into_iter()
            .enumerate()
            .map(|(index, mode)| {
                Self::pick(
                    mode.label().to_string(),
                    id(format!("blend-{layer_id}-{index}")),
                    layer.blend == mode,
                    cx,
                    move |this| {
                        this.document.set_layer_blend(layer_id, mode);
                    },
                )
            })
            .collect();
        self.menu(format!("blend-{layer_id}"), "Blend", picks, cx)
    }

    /// The palette of a part, or of the layers in no part, and the input
    /// each of its slots shows.
    pub(super) fn palette_block(&self, part: Option<Uuid>, cx: &mut Context<Self>) -> gpui::Div {
        let key = part.map_or("top".to_string(), |part| part.to_string());
        let used = self.document.palette_in(part).cloned();
        let kept: BTreeMap<String, String> = used
            .as_ref()
            .map(|used| used.inputs.clone())
            .unwrap_or_default();
        let palettes = palettes_for(&self.inputs())
            .into_iter()
            .enumerate()
            .map(|(index, palette)| {
                let kept = kept.clone();
                Self::pick(
                    palette.name,
                    id(format!("palette-{key}-{index}")),
                    self.document.uses_palette_in(part, palette),
                    cx,
                    move |this| {
                        // A slot the new palette shares keeps its input.
                        let inputs: BTreeMap<String, String> = kept
                            .iter()
                            .filter(|(slot, _)| palette.slots().contains(&slot.as_str()))
                            .map(|(slot, input)| (slot.clone(), input.clone()))
                            .collect();
                        this.document.apply_palette_in(part, palette, &inputs);
                    },
                )
            })
            .collect::<Vec<_>>();
        let mut block = div().flex().flex_col().gap_1().child(Self::field(
            "Palette",
            self.menu(format!("palette-{key}"), "None", palettes, cx),
        ));
        block = block.children(Self::help(
            "A palette replaces the layers it made. Layers you added stay.",
        ));
        let showable = self.showable();
        for (row, (slot, shown)) in kept.into_iter().enumerate() {
            let picks = showable
                .iter()
                .enumerate()
                .map(|(index, input)| {
                    let (slot, input) = (slot.clone(), input.clone());
                    Self::pick(
                        self.document.input_label(&input),
                        id(format!("slot-{key}-{row}-{index}")),
                        input == shown,
                        cx,
                        move |this| {
                            this.document.set_palette_input_in(part, &slot, &input);
                        },
                    )
                })
                .collect();
            block = block.child(Self::field(
                self.document.input_label(&slot),
                self.menu(format!("slot-{key}-{slot}"), "Input", picks, cx),
            ));
        }
        block
    }

    /// The choices of the menu that adds a layer showing an input to a
    /// part, or on top of every layer.
    pub(super) fn add_layer_picks(
        &self,
        part: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> Vec<super::widgets::Pick> {
        let key = part.map_or("top".to_string(), |part| part.to_string());
        // A layer that shows an image file goes on top of every layer.
        let from_file = Self::pick_that_asks(
            "From a file…",
            id(format!("add-layer-{key}-file")),
            cx,
            |this, cx| this.pick_layer_file(cx),
        );
        self.showable()
            .into_iter()
            .enumerate()
            .map(|(index, input)| {
                Self::pick(
                    self.document.input_label(&input),
                    id(format!("add-layer-{key}-{index}")),
                    false,
                    cx,
                    move |this| {
                        let (hue, saturation, blend) = Document::default_tone(&input);
                        let layer = this
                            .document
                            .add_layer_showing(&input, part, hue, saturation, blend);
                        this.selected = Row::Layer(layer);
                    },
                )
            })
            .chain([from_file])
            .collect()
    }

    /// The parts an input goes to, as words for its row in the tree.
    pub(super) fn goes_to(&self, input: &str) -> Option<String> {
        let parts = self.document.parts();
        let mut names: Vec<String> = Vec::new();
        for route in self.document.routes() {
            // An input goes where a layer shows it, or shows a state of it,
            // such as its stars.
            if route.shows != input && route.input != input {
                continue;
            }
            let part = route
                .part
                .and_then(|part| parts.iter().find(|group| group.id == part))
                .map_or("top", |group| group.name.as_str());
            let name = if route.shows == input {
                part.to_string()
            } else {
                format!("{part} ({})", state_word(&route.shows))
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        (!names.is_empty()).then(|| format!("→ {}", names.join(", ")))
    }

    /// Where an input goes: one chip per layer that shows it, and the menu
    /// that adds it to a part. A click on a chip selects the layer.
    pub(super) fn routes_block(&self, input: &str, cx: &mut Context<Self>) -> gpui::Div {
        let parts: Vec<(Uuid, String)> = self
            .document
            .parts()
            .into_iter()
            .map(|part| (part.id, part.name.clone()))
            .collect();
        let chips: Vec<AnyElement> = self
            .document
            .routes()
            .into_iter()
            .filter(|route| route.shows == input || route.input == input)
            .map(|route| {
                let part = route
                    .part
                    .and_then(|part| parts.iter().find(|(id, _)| *id == part))
                    .map_or("Top", |(_, name)| name.as_str())
                    .to_string();
                let part = if route.shows == input {
                    part
                } else {
                    format!("{part} ({})", state_word(&route.shows))
                };
                let layer = route.layer;
                let color = self
                    .layer(layer)
                    .and_then(|layer| layer.color)
                    .unwrap_or([1.0; 3]);
                div()
                    .id(id(format!("route-{layer}")))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .bg(rgb(CONTROL))
                    .text_xs()
                    .child(
                        div()
                            .flex_none()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_sm()
                            .bg(swatch(color, 1.0)),
                    )
                    .child(part)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select(Row::Layer(layer));
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        let unused = chips.is_empty();
        let mut picks: Vec<_> = parts
            .iter()
            .enumerate()
            .map(|(index, (part, name))| {
                let (part, input) = (*part, input.to_string());
                Self::pick(
                    name.clone(),
                    id(format!("route-add-{index}")),
                    false,
                    cx,
                    move |this| {
                        let (hue, saturation, blend) = Document::default_tone(&input);
                        let layer = this.document.add_layer_showing(
                            &input,
                            Some(part),
                            hue,
                            saturation,
                            blend,
                        );
                        this.selected = Row::Layer(layer);
                    },
                )
            })
            .collect();
        let on_top = input.to_string();
        picks.push(Self::pick("Top", "route-add-top", false, cx, move |this| {
            let (hue, saturation, blend) = Document::default_tone(&on_top);
            let layer = this
                .document
                .add_layer_showing(&on_top, None, hue, saturation, blend);
            this.selected = Row::Layer(layer);
        }));
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::field(
                "Goes to",
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .pt_1()
                    .children(chips)
                    .when(unused, |cell| cell.child(Self::note("Not used"))),
            ))
            .child(Self::field("", self.menu("route-add", "Add to", picks, cx)))
    }

    /// The menus over the layers: start from a recipe, or add a part.
    /// Makes the picture from a recipe's parts. A recipe that shows stars
    /// apart has them separated. The comet recipe is fitted to the comet,
    /// as a new comet picture's is: the stars are masked around it and its
    /// stretches reach its head.
    pub(super) fn choose_recipe(&mut self, recipe: &crate::studio_model::Recipe) {
        let inputs = self.inputs();
        self.document.use_recipe(recipe, &inputs);
        if recipe.name == crate::studio_model::COMET_RECIPE.name
            && let Some(store) = self.store_path().map(std::path::Path::to_path_buf)
        {
            super::target_open::fit_comet(&mut self.document, &store);
        }
        self.selected = Row::Final;
        self.separate_stars();
    }

    /// Shows what the partial recipe `recipe` would change and asks before
    /// the picture changes. A second click on the same one takes the
    /// question away.
    pub(super) fn ask_partial_recipe(&mut self, recipe: &'static PartialRecipe) {
        self.recipe_asked = None;
        if self
            .partial_asked
            .as_ref()
            .is_some_and(|asked| asked.name == recipe.name)
        {
            self.partial_asked = None;
            return;
        }
        let inputs = self.inputs();
        let changes = self.document.partial_recipe_changes(recipe, &inputs);
        self.partial_asked = (!changes.is_empty()).then_some(PartialAsked {
            name: recipe.name,
            changes,
            listed_again: false,
        });
    }

    /// Makes the changes the question lists. When the picture has changed
    /// since the list was made, so that the partial recipe would now make
    /// other changes, nothing changes: the question lists the changes
    /// again, and the person confirms that list.
    pub(super) fn confirm_partial_recipe(&mut self, recipe: &'static PartialRecipe) {
        let Some(asked) = self.partial_asked.take() else {
            return;
        };
        let inputs = self.inputs();
        let now = self.document.partial_recipe_changes(recipe, &inputs);
        if now == asked.changes {
            self.choose_partial_recipe(recipe);
        } else if !now.is_empty() {
            self.partial_asked = Some(PartialAsked {
                name: recipe.name,
                changes: now,
                listed_again: true,
            });
        }
    }

    /// Makes the changes of a partial recipe and returns them. One that
    /// shows stars apart has them separated, as a recipe's are.
    pub(super) fn choose_partial_recipe(
        &mut self,
        recipe: &PartialRecipe,
    ) -> Vec<crate::studio_model::RecipeChange> {
        let inputs = self.inputs();
        let changes = self.document.use_partial_recipe(recipe, &inputs);
        if changes.is_empty() {
            return changes;
        }
        // The selected row may be a layer the change removed.
        self.selected = Row::Final;
        self.separate_stars();
        changes
    }

    /// What is shown once a partial recipe is clicked: each change it
    /// makes, with Make these changes and Cancel. `None` until one is
    /// clicked. Picture setup and the layers list both show it; `place`
    /// tells their buttons apart.
    pub(super) fn partial_recipe_confirmation(
        &self,
        place: usize,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let asked = self.partial_asked.as_ref()?;
        let changes = &asked.changes;
        let recipe = PARTIAL_RECIPES
            .iter()
            .find(|recipe| recipe.name == asked.name)?;
        let lines = changes.iter().map(|change| {
            div()
                .flex()
                .gap_1()
                .child(div().flex_none().child("•"))
                .child(
                    div()
                        .when(change.replaces, |line| {
                            line.font_weight(gpui::FontWeight::SEMIBOLD)
                        })
                        .child(change.text.clone()),
                )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(super::panes::WARNING))
                        .text_xs()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .children(asked.listed_again.then_some(PARTIAL_LISTED_AGAIN))
                        .child(partial_recipe_question(recipe))
                        .children(lines)
                        .child(partial_recipe_closing(changes)),
                )
                .child(
                    Self::segmented()
                        .child(Self::act(
                            "Make these changes",
                            ("partial-use", place),
                            true,
                            cx,
                            move |this| this.confirm_partial_recipe(recipe),
                        ))
                        .child(Self::act(
                            "Cancel",
                            ("partial-cancel", place),
                            false,
                            cx,
                            |this| {
                                this.partial_asked = None;
                            },
                        )),
                ),
        )
    }

    /// What is shown once a recipe is clicked: what choosing it replaces,
    /// with Use this recipe and Cancel. `None` until a recipe is clicked.
    /// Picture setup and the layers list both show it; `place` tells their
    /// buttons apart.
    pub(super) fn recipe_confirmation(
        &self,
        place: usize,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let name = self.recipe_asked?;
        let inputs = self.inputs();
        let recipe = self
            .document
            .recipes_for(&inputs)
            .into_iter()
            .find(|recipe| recipe.name == name)?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(super::panes::WARNING))
                        .text_xs()
                        .child(recipe_question(recipe)),
                )
                .child(
                    Self::segmented()
                        .child(Self::act(
                            "Use this recipe",
                            ("recipe-use", place),
                            true,
                            cx,
                            move |this| {
                                this.recipe_asked = None;
                                this.choose_recipe(recipe);
                            },
                        ))
                        .child(Self::act(
                            "Cancel",
                            ("recipe-cancel", place),
                            false,
                            cx,
                            |this| {
                                this.recipe_asked = None;
                            },
                        )),
                ),
        )
    }

    /// Adds a part of `kind` and selects it; a part that shows stars apart
    /// has them separated.
    pub(super) fn add_part_of(&mut self, kind: PartKind) {
        let inputs = self.inputs();
        if let Some(part) = self.document.add_part(kind, &inputs) {
            self.selected = Row::Layer(part);
        }
        self.separate_stars();
    }

    /// The line over the layers: `heading`, which says how they combine,
    /// with **Recipe** at its end, then one row of menus that add to the
    /// stack. The open menu's choices are listed under its row.
    pub(super) fn parts_bar(&self, heading: String, cx: &mut Context<Self>) -> gpui::Div {
        let inputs = self.inputs();
        // The recipes that make the picture again, then the partial
        // recipes the picture can take and does not have yet.
        let mut recipes: Vec<_> = self
            .document
            .recipes_for(&inputs)
            .into_iter()
            .enumerate()
            .map(|(index, recipe)| {
                let asked = self.recipe_asked == Some(recipe.name);
                Self::pick(recipe.name, ("recipe", index), asked, cx, move |this| {
                    this.partial_asked = None;
                    this.recipe_asked = Some(recipe.name);
                })
            })
            .collect();
        let partial: Vec<_> = self
            .document
            .partial_recipes_for(&inputs)
            .into_iter()
            .filter(|recipe| !self.document.has_partial_recipe(recipe, &inputs))
            .enumerate()
            .map(|(index, recipe)| {
                let asked = self
                    .partial_asked
                    .as_ref()
                    .is_some_and(|asked| asked.name == recipe.name);
                Self::pick(recipe.name, ("partial", index), asked, cx, move |this| {
                    this.ask_partial_recipe(recipe);
                })
            })
            .collect();
        if !partial.is_empty() {
            if !recipes.is_empty() {
                recipes.insert(0, Self::pick_heading(RECIPES_HEADING, "recipe-heading"));
            }
            recipes.push(Self::pick_heading(
                PARTIAL_RECIPES_HEADING,
                "partial-heading",
            ));
            recipes.extend(partial);
        }
        let kinds = PartKind::ALL
            .into_iter()
            .filter(|kind| self.document.part_fits(*kind, &inputs))
            .enumerate()
            .map(|(index, kind)| {
                Self::pick(kind.label(), ("add-part", index), false, cx, move |this| {
                    this.add_part_of(kind);
                })
            })
            .collect();
        let layers = self.add_layer_picks(self.part_in_hand(), cx);
        let adjustments = Self::add_adjustment_picks(cx);
        let tools = Self::add_tool_picks(cx);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap_2()
                    .child(Self::heading(heading))
                    .child(self.menu_head(
                        "recipe",
                        "Recipe",
                        "Recipe",
                        "Rebuild the picture, or add to it",
                        true,
                        cx,
                    )),
            )
            .children(self.menu_picks("recipe", recipes))
            // Picture setup shows the question itself while it is open.
            .children(
                (!self.setup_open)
                    .then(|| self.recipe_confirmation(1, cx))
                    .flatten(),
            )
            .children(
                (!self.setup_open)
                    .then(|| self.partial_recipe_confirmation(1, cx))
                    .flatten(),
            )
            // What goes into the stack is added here, beside the stack: a
            // part, a layer into the selected part, an adjustment or a tool
            // right above the selected layer.
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(Self::note("Add"))
                    .child(self.menu_head(
                        "add-part",
                        "Part",
                        "Add part",
                        "A set of layers made together",
                        false,
                        cx,
                    ))
                    .child(self.menu_head(
                        "add-layer",
                        "Layer",
                        "Add layer",
                        "Show an input or a file",
                        false,
                        cx,
                    ))
                    .child(self.menu_head(
                        "add-adjustment",
                        "Adjustment",
                        "Add adjustment",
                        "Above the selected layer",
                        false,
                        cx,
                    ))
                    .child(self.menu_head(
                        "add-tool-layer",
                        "Tool",
                        "Add tool",
                        "Above the selected layer",
                        false,
                        cx,
                    )),
            )
            .children(self.menu_picks("add-part", kinds))
            .children(self.menu_picks("add-layer", layers))
            .children(self.menu_picks("add-adjustment", adjustments))
            .children(self.menu_picks("add-tool-layer", tools))
            .when(self.stars_missing() && !self.is_running(), |bar| {
                bar.child(Self::note(
                    "The stars layers show no stars yet: their inputs' stars have not been removed. Choose the recipe again to remove them with a star removal tool and prepare the store, or give each input a star removal tool and run the tools.",
                ))
            })
    }

    /// Removes a part with its layers.
    pub(super) fn remove_part(&mut self, part: Uuid) {
        self.document.remove_part(part);
        self.selected = Row::Final;
    }
}

/// What a state of an input is, in a word: `stars` for `ha@stars`, `line`
/// for `ha@line`.
fn state_word(channel: &str) -> &str {
    channel.split_once('@').map_or(channel, |(_, state)| state)
}

/// What PSF Studio asks before it makes the picture again from `recipe`:
/// what the recipe replaces, what stays, and how to go back.
pub(super) fn recipe_question(recipe: &crate::studio_model::Recipe) -> String {
    let mut question = format!(
        "Use the recipe {}? It replaces the layers that show your inputs, and the parts they are in. Adjustment layers stay.",
        recipe.name
    );
    if let Some(changes) = recipe.step_changes() {
        question.push(' ');
        question.push_str(changes);
    }
    question.push_str(" You can undo this.");
    question
}

/// The partial recipe a person clicked and has not confirmed yet.
pub(crate) struct PartialAsked {
    pub(crate) name: &'static str,
    /// The changes the question lists.
    pub(crate) changes: Vec<crate::studio_model::RecipeChange>,
    /// Whether the list was made again at Make these changes, because the
    /// picture had changed since the click.
    pub(crate) listed_again: bool,
}

/// Shown over the question when its list was made again.
pub(super) const PARTIAL_LISTED_AGAIN: &str =
    "The picture changed after you chose this, so nothing was changed. This is the list for the picture as it is now.";

/// The heading over the recipes that make the picture again, in the Recipe
/// menu.
pub(super) const RECIPES_HEADING: &str = "Start again from a recipe";

/// The heading over the partial recipes, in the Recipe menu and in Picture
/// setup.
pub(super) const PARTIAL_RECIPES_HEADING: &str = "Add to this picture";

/// What PSF Studio asks before it makes a partial recipe's changes. The
/// changes follow it, one to a line.
pub(super) fn partial_recipe_question(recipe: &PartialRecipe) -> String {
    format!(
        "Add {} to this picture? PSF Studio makes these changes:",
        recipe.name
    )
}

/// What follows a partial recipe's changes: what stays, and how to go
/// back.
pub(super) fn partial_recipe_closing(changes: &[crate::studio_model::RecipeChange]) -> String {
    let mut closing = String::new();
    if changes.iter().any(|change| change.replaces) {
        closing.push_str("The changes in bold remove or replace something in the picture. ");
    }
    closing.push_str("Everything else stays. You can undo this.");
    closing
}

#[cfg(test)]
mod tests {
    use super::{partial_recipe_closing, partial_recipe_question, recipe_question};
    use crate::studio_model::{RecipeChange, PARTIAL_RECIPES, RECIPES};

    #[test]
    fn the_question_before_a_partial_recipe_says_what_stays() {
        let recipe = PARTIAL_RECIPES
            .iter()
            .find(|recipe| recipe.name == "Super luminance")
            .unwrap();
        assert_eq!(
            partial_recipe_question(recipe),
            "Add Super luminance to this picture? PSF Studio makes these changes:"
        );
        let adds = RecipeChange {
            text: "Adds a part.".to_string(),
            replaces: false,
        };
        let replaces = RecipeChange {
            text: "Removes a part.".to_string(),
            replaces: true,
        };
        assert_eq!(
            partial_recipe_closing(std::slice::from_ref(&adds)),
            "Everything else stays. You can undo this."
        );
        assert_eq!(
            partial_recipe_closing(&[adds, replaces]),
            "The changes in bold remove or replace something in the picture. Everything else stays. You can undo this."
        );
    }

    fn question(name: &str) -> String {
        let recipe = RECIPES.iter().find(|recipe| recipe.name == name).unwrap();
        recipe_question(recipe)
    }

    #[test]
    fn the_question_before_a_recipe_says_what_the_recipe_changes() {
        let plain = question("LRGB");
        assert!(plain.starts_with("Use the recipe LRGB?"));
        assert!(plain.contains("Adjustment layers stay."));
        assert!(plain.ends_with("You can undo this."));
        assert!(!plain.contains("Masked"));

        // A recipe that changes steps says which.
        let masked = question("LRGB with a Masked stretch");
        assert!(masked.contains("first Stretch step of luminance, red, green and blue to Masked"));
        assert!(masked.contains("adds a Curves layer on top"));
    }
}
