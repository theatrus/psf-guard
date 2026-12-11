//! Setup: what the picture is made of, in one place.
//!
//! **Setup** is a row fixed at the foot of the tree: it draws nothing, so it
//! is not one of the rows the picture is made from, and it stays in view
//! while they scroll. Choosing it shows, over the
//! canvas, the recipe the layers started from, where each input goes, and a
//! card for each part. Nothing here is stored apart from the layers: every
//! line is read from the document as it is, and every control changes the
//! same layers the tree lists, so the tree stays in view and agrees with it.
//! Choosing any other row of the tree shows the canvas again.

use super::panes::{swatch, CONTROL, PANE, QUIET, SELECTED, TEXT};
use super::Studio;
use crate::studio_model::{color_word, LayerRecord, LayerSource, PartKind, Row};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, SharedString};
use psf_studio_core::osc::OscMode;
use psf_studio_core::prepare::{osc_origins, OscOrigin};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// What a picture's sources folder records about each input's stack.
pub(super) struct ReadStackFacts {
    /// The store of the picture the facts were read for. `None` for a
    /// picture with no store on this computer.
    store: Option<PathBuf>,
    facts: Vec<psf_studio_core::prepare::StackFacts>,
}

/// Whether the stacks' facts are to be read now: an input or its Stack row
/// is selected, and `read` holds none for the picture whose store is
/// `store`.
fn stack_facts_due(selected: &Row, read: Option<&ReadStackFacts>, store: Option<&Path>) -> bool {
    matches!(selected, Row::InputStack(_) | Row::Input(_))
        && read.is_none_or(|read| read.store.as_deref() != store)
}

fn id(text: String) -> SharedString {
    SharedString::from(text)
}

impl Studio {
    /// Shows Setup over the canvas.
    pub(super) fn open_setup(&mut self) {
        self.open_menu = None;
        self.setup_open = true;
        self.osc_sources = self.read_osc_sources();
    }

    /// The one-shot-color stack files the open picture was split from, as
    /// its sources folder lists them. Empty for a picture from mono stacks
    /// or from a server, whose stacks the server splits.
    pub(super) fn read_osc_sources(&self) -> Vec<OscOrigin> {
        self.store_path()
            .map(|store| osc_origins(&psf_studio_core::tools::host::sources_folder(store)))
            .unwrap_or_default()
    }

    /// Reads what the open picture's sources folder records about each
    /// input's stack: two small files. Nothing is recorded for a picture
    /// with no store on this computer.
    pub(super) fn read_stack_facts(&mut self) {
        let store = self.store_path().map(Path::to_path_buf);
        let facts = store
            .as_deref()
            .map(|store| {
                psf_studio_core::prepare::stack_facts(
                    &psf_studio_core::tools::host::sources_folder(store),
                )
            })
            .unwrap_or_default();
        self.stack_facts = Some(ReadStackFacts { store, facts });
    }

    /// Reads the stacks' facts when a Stack row is selected and they were
    /// not read for the open picture. [`Self::select`] reads them for a row
    /// a person selects. This covers a Stack row selected any other way:
    /// the row remembered from the last run, or a row that stays selected
    /// while another picture opens.
    pub(super) fn follow_stack_facts(&mut self) {
        if stack_facts_due(&self.selected, self.stack_facts.as_ref(), self.store_path()) {
            self.read_stack_facts();
        }
    }

    /// What was read about `channel`'s stack for the open picture. `None`
    /// when the picture's folder does not list the stack, or nothing was
    /// read for this picture yet: see [`Self::stack_facts_read`].
    pub(super) fn stack_facts_of(
        &self,
        channel: &str,
    ) -> Option<&psf_studio_core::prepare::StackFacts> {
        self.stack_facts
            .as_ref()
            .filter(|read| read.store.as_deref() == self.store_path())?
            .facts
            .iter()
            .find(|facts| facts.channel == channel)
    }

    /// Whether the stacks' facts were read for the open picture.
    pub(super) fn stack_facts_read(&self) -> bool {
        self.stack_facts
            .as_ref()
            .is_some_and(|read| read.store.as_deref() == self.store_path())
    }

    /// The one-shot-color stacks of the picture, each with its mode and the
    /// other modes to open it in.
    fn osc_block(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.osc_sources.is_empty() {
            return None;
        }
        let rows: Vec<AnyElement> = self
            .osc_sources
            .iter()
            .enumerate()
            .map(|(index, origin)| {
                let name = origin.file.file_name().map_or_else(
                    || origin.file.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                let filter = match &origin.filter {
                    Some(filter) => format!("Filter {filter}"),
                    None => "No FILTER header".to_string(),
                };
                let modes: Vec<AnyElement> = OscMode::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(at, mode)| {
                        let chosen = mode == origin.split.mode;
                        let file = origin.file.clone();
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .w(px(250.0))
                            .child(Self::act(
                                mode.label(),
                                id(format!("setup-osc-{index}-{at}")),
                                chosen,
                                cx,
                                move |this| {
                                    if !chosen {
                                        this.open_in_osc_mode(&file, mode);
                                    }
                                },
                            ))
                            .child(Self::note(mode.help()))
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(CONTROL))
                    .child(div().child(name))
                    .child(Self::note(filter))
                    .child(div().flex().flex_wrap().gap_2().children(modes))
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .child(Self::heading("One-shot-color stacks: what each is split into"))
                .children(rows)
                .child(Self::note(
                    "Choosing another mode opens the same stack files as another picture, with that mode's inputs. This picture stays as it is.",
                ))
                .into_any_element(),
        )
    }

    /// The Setup row, fixed at the foot of the tree: it opens Setup over
    /// the canvas. It is not one of the rows the picture is made from.
    pub(super) fn setup_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let parts = self.top_parts().len();
        let words = match &self.document.recipe {
            Some(recipe) => format!("{recipe} · {}", super::panes::counted(parts, "part")),
            None => super::panes::counted(parts, "part"),
        };
        // One line, drawn as a button and not as a row of the tree: an
        // icon, the name, what the picture is made with, and an arrow.
        // The name says whose setup it is: the picture's, not the
        // program's, whose settings are behind the gear in the top bar.
        div()
            .id("setup-row")
            .px_2()
            .py(px(3.0))
            .rounded_md()
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_2()
            .border_1()
            .border_color(rgb(SELECTED))
            .bg(rgb(if self.setup_open { SELECTED } else { PANE }))
            .hover(|row| row.bg(rgb(CONTROL)))
            .child(super::top_bar::icon(super::icons::PICTURE_SETUP, TEXT))
            .child(div().flex_none().text_sm().child("Picture setup"))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(Self::note(words).truncate()),
            )
            .child(div().flex_none().text_color(rgb(QUIET)).child("›"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_setup();
                cx.notify();
            }))
            .into_any_element()
    }

    /// The parts at the top of the stack, top first: the groups no other
    /// group holds.
    fn top_parts(&self) -> Vec<LayerRecord> {
        let mut parts: Vec<LayerRecord> = self
            .document
            .parts()
            .into_iter()
            .filter(|part| part.group.is_none())
            .cloned()
            .collect();
        parts.reverse();
        parts
    }

    /// What a part shows, top first as the tree lists it: "Ha as green,
    /// OIII as teal".
    fn part_members(&self, part: Uuid) -> String {
        let members: Vec<&LayerRecord> = self.document.group_members(part).collect();
        let shown: Vec<String> = members
            .into_iter()
            .rev()
            .filter_map(|layer| match &layer.source {
                LayerSource::Band { band } => Some(match layer.color {
                    Some(color) => format!(
                        "{} as {}",
                        self.document.input_label(band),
                        color_word(color)
                    ),
                    None => self.document.input_label(band),
                }),
                LayerSource::Group => Some(format!("the group {}", layer.name)),
                _ => None,
            })
            .collect();
        if shown.is_empty() {
            "No layers yet".to_string()
        } else {
            shown.join(", ")
        }
    }

    /// Setup, over the canvas.
    pub(super) fn setup_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let inputs = self.inputs();
        let recipe_now = self.document.recipe.clone();
        let recipes: Vec<AnyElement> = self
            .document
            .recipes_for(&inputs)
            .into_iter()
            .enumerate()
            .map(|(index, recipe)| {
                let chosen = recipe_now.as_deref() == Some(recipe.name);
                let asked = self.recipe_asked == Some(recipe.name);
                // The whole card is the control: it is outlined, it
                // lights up under the pointer, and its last line is what a
                // click does.
                div()
                    .id(("setup-recipe", index))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(px(230.0))
                    .p_2()
                    .rounded_md()
                    .border_2()
                    .border_color(rgb(if chosen || asked { SELECTED } else { QUIET }))
                    .bg(rgb(if chosen { SELECTED } else { CONTROL }))
                    .cursor_pointer()
                    .hover(|card| card.border_color(rgb(TEXT)))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(recipe.name),
                    )
                    // The help fills the card, so the last line of every
                    // card in a row sits at the same height.
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(rgb(if chosen { TEXT } else { QUIET }))
                            .child(recipe.help),
                    )
                    .child(
                        div()
                            .mt_1()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .bg(rgb(if chosen { SELECTED } else { PANE }))
                            .child(if asked {
                                "Chosen. Confirm below."
                            } else if chosen {
                                "In use"
                            } else {
                                "Choose"
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_menu = None;
                        this.partial_asked = None;
                        this.recipe_asked = (!asked).then_some(recipe.name);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        // The partial recipes the picture can take. The whole card is the
        // control, as a recipe's is; one the picture has already is not.
        let partial: Vec<AnyElement> = self
            .document
            .partial_recipes_for(&inputs)
            .into_iter()
            .enumerate()
            .map(|(index, recipe)| {
                let has = self.document.has_partial_recipe(recipe, &inputs);
                let asked = self
                    .partial_asked
                    .as_ref()
                    .is_some_and(|asked| asked.name == recipe.name);
                div()
                    .id(("setup-partial", index))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(px(230.0))
                    .p_2()
                    .rounded_md()
                    .border_2()
                    .border_color(rgb(if asked { SELECTED } else { QUIET }))
                    .bg(rgb(CONTROL))
                    .when(!has, |card| {
                        card.cursor_pointer()
                            .hover(|card| card.border_color(rgb(TEXT)))
                    })
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(recipe.name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(rgb(QUIET))
                            .child(recipe.help),
                    )
                    .child(
                        div()
                            .mt_1()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .bg(rgb(PANE))
                            .when(has, |line| line.text_color(rgb(QUIET)))
                            .child(if asked {
                                "Chosen. Confirm below."
                            } else if has {
                                "In the picture"
                            } else {
                                "Choose"
                            }),
                    )
                    .when(!has, |card| {
                        card.on_click(cx.listener(move |this, _, _, cx| {
                            this.open_menu = None;
                            this.ask_partial_recipe(recipe);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                    })
                    .into_any_element()
            })
            .collect();

        let input_rows: Vec<AnyElement> = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let picked = input.clone();
                div()
                    .flex()
                    .gap_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(CONTROL))
                    .child(
                        div()
                            .id(("setup-input", index))
                            .w(px(150.0))
                            .flex_none()
                            .cursor_pointer()
                            .child(div().child(self.document.input_label(input)))
                            .child(Self::note(self.tool_words(input)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select(Row::Input(picked.clone()));
                                cx.notify();
                            })),
                    )
                    .child(div().w(px(420.0)).child(self.routes_block(input, cx)))
                    .into_any_element()
            })
            .collect();

        let cards: Vec<AnyElement> = self
            .top_parts()
            .into_iter()
            .enumerate()
            .map(|(index, part)| self.part_card(index, &part, cx))
            .collect();
        let kinds = PartKind::ALL
            .into_iter()
            .filter(|kind| self.document.part_fits(*kind, &inputs))
            .enumerate()
            .map(|(index, kind)| {
                Self::pick(
                    kind.label(),
                    ("setup-add-part", index),
                    false,
                    cx,
                    move |this| {
                        this.add_part_of(kind);
                    },
                )
            })
            .collect();

        div()
            .id("setup")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(PANE))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            // Setup covers the canvas: the mouse goes no further.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Picture setup"),
                    )
                    .child(Self::act("Show the canvas", "setup-close", false, cx, |this| {
                        this.setup_open = false;
                    })),
            )
            .child(Self::note(
                "What the picture is made of. Each line is read from the layers in the tree, and each control changes them, so the tree and Picture setup always agree.",
            ))
            .child(Self::heading("Recipe"))
            .child(div().flex().flex_wrap().gap_2().children(recipes))
            .children(self.recipe_confirmation(0, cx))
            .child(Self::note(match recipe_now {
                Some(recipe) => format!(
                    "The picture uses the recipe {recipe}. To change it, click another recipe. PSF Studio shows what the recipe replaces and asks before it changes the picture."
                ),
                None => "Click a recipe to choose it. PSF Studio shows what the recipe replaces and asks before it changes the picture.".to_string(),
            }))
            .when(!partial.is_empty(), |setup| {
                setup
                    .child(Self::heading(super::parts::PARTIAL_RECIPES_HEADING))
                    .child(div().flex().flex_wrap().gap_2().children(partial))
                    .children(self.partial_recipe_confirmation(0, cx))
                    .child(Self::note(
                        "Each of these adds one thing to the picture, or changes some of its steps. The rest of the picture stays as it is. Click one to read what it changes; PSF Studio asks before it changes the picture.",
                    ))
            })
            .children(self.setup_stacking_block(cx))
            .children(self.setup_server_stacks_block(cx))
            .children(self.setup_files_block(cx))
            .children(self.osc_block(cx))
            .child(Self::heading("Inputs: their tools, and where each goes"))
            .child(div().flex().flex_col().children(input_rows))
            .child(Self::heading("Parts, top first"))
            .child(div().flex().flex_wrap().gap_3().children(cards))
            .child(div().w(px(240.0)).child(self.menu("setup-add-part", "Add part", kinds, cx)))
            .into_any_element()
    }

    /// One part's card: what it shows, its blend and palette, and what can
    /// be done with it.
    fn part_card(&self, index: usize, part: &LayerRecord, cx: &mut Context<Self>) -> AnyElement {
        let part_id = part.id;
        let color = part.color.unwrap_or([1.0; 3]);
        div()
            .w(px(320.0))
            .p_3()
            .rounded_md()
            .bg(rgb(CONTROL))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id(id(format!("setup-part-{index}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_none()
                            .w(px(10.0))
                            .h(px(10.0))
                            .rounded_sm()
                            .bg(swatch(color, 1.0)),
                    )
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(part.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(QUIET))
                            .child(if part.visible { "" } else { "hidden" }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select(Row::Layer(part_id));
                        cx.notify();
                    })),
            )
            .child(Self::note(self.part_members(part_id)))
            .child(Self::field("Blend", self.blend_menu(part, cx)))
            .child(self.palette_block(Some(part_id), cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(Self::act(
                        "Move up",
                        ("setup-part-up", index),
                        false,
                        cx,
                        move |this| {
                            this.document.step_layer(part_id, true);
                        },
                    ))
                    .child(Self::act(
                        "Move down",
                        ("setup-part-down", index),
                        false,
                        cx,
                        move |this| {
                            this.document.step_layer(part_id, false);
                        },
                    ))
                    .child(Self::act(
                        "Remove part",
                        ("setup-part-remove", index),
                        false,
                        cx,
                        move |this| {
                            this.remove_part(part_id);
                        },
                    )),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod stack_facts_tests {
    use super::*;

    fn read_for(store: Option<&str>) -> ReadStackFacts {
        ReadStackFacts {
            store: store.map(PathBuf::from),
            facts: Vec::new(),
        }
    }

    /// A Stack row selected without a click, as the row remembered from
    /// the last run is, has its facts read. So has one that stays selected
    /// while another picture opens.
    #[test]
    fn a_stack_row_selected_without_a_click_has_its_facts_read() {
        let stack = Row::InputStack("ha".to_string());
        let store = Path::new("/pictures/iris/store");
        // Selected at launch: nothing read yet.
        assert!(stack_facts_due(&stack, None, Some(store)));
        // Read for this picture: not read again at every look.
        let read = read_for(Some("/pictures/iris/store"));
        assert!(!stack_facts_due(&stack, Some(&read), Some(store)));
        // Another picture opened with the row still selected.
        let other = Path::new("/pictures/veil/store");
        assert!(stack_facts_due(&stack, Some(&read), Some(other)));
        // A picture with no store has nothing to read twice.
        assert!(stack_facts_due(&stack, Some(&read), None));
        assert!(!stack_facts_due(&stack, Some(&read_for(None)), None));
        // An input's row shows where its stack saturates.
        assert!(stack_facts_due(
            &Row::Input("ha".to_string()),
            None,
            Some(store)
        ));
        // No other row needs the facts.
        assert!(!stack_facts_due(&Row::Combined, None, Some(store)));
    }
}
