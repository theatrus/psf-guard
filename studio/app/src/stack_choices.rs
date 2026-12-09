//! How a picture from light frames is stacked: the stacking method, a
//! drizzle, and which lights frame selection leaves out. The start page
//! sets these for a new picture, and Setup changes them for the open one
//! ([`StackingChoices`]).
//!
//! The choices, their labels, help and defaults are PSF Guard's
//! ([`StackingChoices::choice_list`]): its Stacking settings page draws the
//! method's from the same list, so the two apps offer and explain the same
//! choices.

use super::panes::QUIET;
use super::Studio;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, SharedString};
use psf_stacking::choices::{self, ChoiceGroup, Control, Preset, Setting};
use psf_stacking::workspace::StackingChoices;

/// Which picture the choices are for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChoicesFor {
    /// The picture the start page stacks.
    NewPicture,
    /// The open picture, whose request Setup changes.
    OpenPicture,
}

/// A row of the choices: its label, then its buttons.
pub(super) fn row(label: impl Into<SharedString>, controls: gpui::Div) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .pt_1()
        .child(
            div()
                .w(px(150.0))
                .flex_none()
                .text_xs()
                .text_color(rgb(QUIET))
                .child(label.into()),
        )
        .child(controls.flex().flex_wrap().gap_1().text_xs())
}

/// `choices` with a preset of the method chosen.
fn with_preset(choices: StackingChoices, preset: &Preset) -> Option<StackingChoices> {
    let method = serde_json::from_value(preset.apply(&choices::json(&choices.method))).ok()?;
    Some(StackingChoices { method, ..choices })
}

/// `choices` with `sets` applied, when the result is a usable set of
/// choices.
fn with_settings(choices: StackingChoices, sets: &[Setting]) -> Option<StackingChoices> {
    let next = choices::apply(&choices, sets).ok()?;
    next.validate().ok().map(|()| next)
}

/// A number as a button shows it: no decimals for a whole one.
fn number_label(value: f64, unit: &str) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}{unit}")
    } else {
        format!("{value}{unit}")
    }
}

impl Studio {
    /// Changes the choices of the new picture or of the open one.
    fn choose_stacking(&mut self, place: ChoicesFor, choices: StackingChoices) {
        match place {
            ChoicesFor::NewPicture => self.choose_frames_stacking(choices),
            ChoicesFor::OpenPicture => {
                if let Err(why) = self.change_stacking_choices(choices) {
                    self.say(&why);
                }
            }
        }
    }

    /// Buttons that each set the choices to one of `items`: its label,
    /// whether it is the current choice, and the choices it sets.
    fn choice_buttons(
        id: &str,
        place: ChoicesFor,
        items: Vec<(String, bool, StackingChoices)>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let place_id = match place {
            ChoicesFor::NewPicture => "start",
            ChoicesFor::OpenPicture => "setup",
        };
        let buttons: Vec<_> = items
            .into_iter()
            .enumerate()
            .map(|(index, (label, on, next))| {
                let id = SharedString::from(format!("stack-{place_id}-{id}-{index}"));
                Self::act(label, id, on, cx, move |this| {
                    this.choose_stacking(place, next)
                })
            })
            .collect();
        div().children(buttons)
    }

    /// The rows that set how a picture is stacked: the method's presets,
    /// each of the method's choices, then frame selection. A group that
    /// does not apply to the current choices, such as the drop size without
    /// a drizzle, is left out.
    pub(super) fn stack_choice_rows(
        &self,
        choices: StackingChoices,
        place: ChoicesFor,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (presets, groups) = StackingChoices::choice_list();
        let current = choices::json(&choices);
        let method = choices::json(&choices.method);
        let mut rows = Vec::new();

        let chosen = presets.iter().find(|preset| preset.is(&method));
        let preset_buttons = presets
            .iter()
            .filter_map(|preset| {
                Some((
                    preset.label.clone(),
                    chosen.is_some_and(|chosen| chosen.label == preset.label),
                    with_preset(choices, preset)?,
                ))
            })
            .collect();
        rows.push(
            row(
                "Method",
                Self::choice_buttons("preset", place, preset_buttons, cx),
            )
            .into_any_element(),
        );
        rows.push(
            Self::note(SharedString::from(match chosen {
                Some(preset) => preset.help.clone(),
                None => "Custom: the choices below differ from every preset.".to_string(),
            }))
            .into_any_element(),
        );

        for group in groups {
            // Studio has no quality grades: it always chooses the
            // reference frame by Seiza's score.
            if group.needs_grades || !group.applies(&current) {
                continue;
            }
            rows.extend(Self::group_rows(&group, choices, &current, place, cx));
        }
        rows
    }

    /// One group's row of buttons, and a note with the chosen option's
    /// help, or the group's.
    fn group_rows(
        group: &ChoiceGroup,
        choices: StackingChoices,
        current: &serde_json::Value,
        place: ChoicesFor,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (items, note) = match &group.control {
            Control::Options { options } => {
                let items = options
                    .iter()
                    .filter_map(|option| {
                        Some((
                            option.label.clone(),
                            choices::holds(current, &option.sets),
                            with_settings(choices, &option.sets)?,
                        ))
                    })
                    .collect::<Vec<_>>();
                let chosen = options
                    .iter()
                    .find(|option| choices::holds(current, &option.sets))
                    .map(|option| option.help.clone())
                    .filter(|help| !help.is_empty());
                let note = match (&group.help, chosen) {
                    (Some(group), Some(chosen)) => Some(format!("{chosen} {group}")),
                    (group, chosen) => chosen.or_else(|| group.clone()),
                };
                (items, note)
            }
            Control::Number {
                path, unit, steps, ..
            } => {
                let value = choices::get(current, path).and_then(serde_json::Value::as_f64);
                let items = steps
                    .iter()
                    .filter_map(|&step| {
                        Some((
                            number_label(step, unit),
                            value == Some(step),
                            with_settings(choices, &[Setting::new(path.clone(), step)])?,
                        ))
                    })
                    .collect();
                (items, group.help.clone())
            }
        };
        let mut rows = vec![row(
            group.legend.clone(),
            Self::choice_buttons(&group.key, place, items, cx),
        )
        .into_any_element()];
        if let Some(note) = note {
            rows.push(Self::note(SharedString::from(note)).into_any_element());
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_stacking::stacking::{StackDrizzle, StackFinalPass, StackMethod};
    use psf_stacking::workspace::FrameSelection;

    #[test]
    fn every_choice_studio_offers_is_usable() {
        let (presets, groups) = StackingChoices::choice_list();
        let start = StackingChoices {
            method: StackMethod {
                drizzle: Some(StackDrizzle {
                    scale: 2,
                    drop_shrink: None,
                }),
                ..StackMethod::default()
            },
            selection: Some(FrameSelection::default()),
        };
        for preset in &presets {
            assert!(with_preset(start, preset).is_some(), "{}", preset.label);
        }
        for group in groups.iter().filter(|group| !group.needs_grades) {
            match &group.control {
                Control::Options { options } => {
                    for option in options {
                        let next = with_settings(start, &option.sets)
                            .unwrap_or_else(|| panic!("{}: {}", group.key, option.label));
                        assert!(choices::holds(&choices::json(&next), &option.sets));
                    }
                }
                Control::Number { path, steps, .. } => {
                    for &step in steps {
                        assert!(with_settings(start, &[Setting::new(path.clone(), step)]).is_some());
                    }
                }
            }
        }
    }

    #[test]
    fn the_draft_preset_drops_the_drizzle_and_keeps_selection() {
        let (presets, _) = StackingChoices::choice_list();
        let draft = presets
            .iter()
            .find(|preset| preset.label == "Draft")
            .unwrap();
        let start = StackingChoices {
            method: StackMethod {
                drizzle: Some(StackDrizzle {
                    scale: 3,
                    drop_shrink: Some(0.5),
                }),
                ..StackMethod::default()
            },
            selection: Some(FrameSelection::default()),
        };
        let next = with_preset(start, draft).unwrap();
        assert_eq!(next.method.final_pass, StackFinalPass::Draft);
        assert_eq!(next.method.drizzle, None);
        assert_eq!(next.selection, start.selection);
    }

    #[test]
    fn whole_numbers_show_without_decimals() {
        assert_eq!(number_label(1.0, "°"), "1°");
        assert_eq!(number_label(2.5, "°"), "2.5°");
    }
}
