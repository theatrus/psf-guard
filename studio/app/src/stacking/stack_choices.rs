//! How a picture from light frames is stacked: the stacking method, a
//! drizzle, and which lights frame selection leaves out. The start page
//! sets these for a new picture, and Setup changes them for the open one
//! ([`StackingChoices`]).
//!
//! The choices, their labels, help, defaults and sections are PSF Guard's
//! ([`StackingChoices::choice_list`]): its Stacking settings page draws the
//! method's from the same list, so the two apps offer and explain the same
//! choices. A section, such as Method details, is collapsed above a
//! summary of its choices until a person opens it, or while its choices
//! are custom ([`OpenSections`]).

use super::page::SettingRow;
use super::widgets::{column, ButtonRow};
use super::{servers, Studio};
use gpui::{prelude::*, AnyElement, Context, SharedString};
use psf_stacking::choices::{
    self, ChoiceGroup, ChoiceList, ChoiceSection, Control, Preset, Setting,
};
use psf_stacking::workspace::StackingChoices;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Which picture the choices are for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChoicesFor {
    /// The picture the start page stacks.
    NewPicture,
    /// The open picture, whose request Setup changes.
    OpenPicture,
}

impl ChoicesFor {
    /// The part of a control's id that keeps the start page's controls
    /// apart from Setup's.
    fn id(self) -> &'static str {
        match self {
            ChoicesFor::NewPicture => "start",
            ChoicesFor::OpenPicture => "setup",
        }
    }
}

/// `choices` with a preset of the method chosen.
fn with_preset(
    list: &ChoiceList,
    choices: StackingChoices,
    preset: &Preset,
) -> Option<StackingChoices> {
    serde_json::from_value(list.apply_preset(preset, &choices::json(&choices))).ok()
}

/// `choices` with `sets` applied, when the result is a usable set of
/// choices.
fn with_settings(choices: StackingChoices, sets: &[Setting]) -> Option<StackingChoices> {
    let next = choices::apply(&choices, sets).ok()?;
    next.validate().ok().map(|()| next)
}

/// The sections of the stacking choices a person opened or closed, kept in
/// `stack-sections.json` in Studio's settings folder. The start page and
/// Setup share them. A section nobody has opened or closed is open while
/// its choices are custom.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct OpenSections {
    /// Whether each section a person opened or closed is open, by key.
    open: BTreeMap<String, bool>,
}

impl OpenSections {
    fn file() -> PathBuf {
        servers::settings_folder().join("stack-sections.json")
    }

    /// The sections as a person last left them.
    pub(super) fn read() -> Self {
        Self::read_from(&Self::file())
    }

    fn read_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn write_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(settings) = path.parent() {
            std::fs::create_dir_all(settings)?;
        }
        let text = serde_json::to_string_pretty(self)?;
        // Written beside the file and renamed, so a stop part way leaves the
        // sections kept before.
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, text).and_then(|()| std::fs::rename(&partial, path))
    }

    /// Whether `section` is open for the choices `value`.
    fn is_open(
        &self,
        list: &ChoiceList,
        section: &ChoiceSection,
        value: &serde_json::Value,
    ) -> bool {
        self.open
            .get(&section.key)
            .copied()
            .unwrap_or_else(|| list.opens_by_itself(section, value))
    }

    /// Opens or closes the section `key`, and keeps it so. When the file
    /// cannot be written, the section stays so until Studio quits.
    fn set(&mut self, key: &str, open: bool) {
        self.open.insert(key.to_string(), open);
        let _ = self.write_to(&Self::file());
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
    ) -> ButtonRow {
        let buttons: Vec<_> = items
            .into_iter()
            .enumerate()
            .map(|(index, (label, on, next))| {
                let id = SharedString::from(format!("stack-{}-{id}-{index}", place.id()));
                Self::act(label, id, on, cx, move |this| {
                    this.choose_stacking(place, next)
                })
            })
            .collect();
        Self::choice_flow().children(buttons)
    }

    /// The rows that set how a picture is stacked: the method's presets,
    /// each of the method's choices, then frame selection. A group that
    /// does not apply to the current choices, such as the drop size without
    /// a drizzle, is left out. A closed section shows a summary of its
    /// choices in place of its groups.
    pub(super) fn stack_choice_rows(
        &self,
        choices: StackingChoices,
        place: ChoicesFor,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let list = StackingChoices::choice_list();
        let current = choices::json(&choices);
        let mut rows = Vec::new();

        let chosen = list.preset_of(&current);
        let preset_buttons = list
            .presets
            .iter()
            .filter_map(|preset| {
                Some((
                    preset.label.clone(),
                    chosen.is_some_and(|chosen| chosen.label == preset.label),
                    with_preset(&list, choices, preset)?,
                ))
            })
            .collect();
        rows.push(
            SettingRow::new(
                "Method",
                Self::choice_buttons("preset", place, preset_buttons, cx),
            )
            .note(match chosen {
                Some(preset) => preset.help.clone(),
                None => "Custom: the choices differ from every preset.".to_string(),
            })
            .into_any_element(),
        );

        // Studio has no quality grades: it always chooses the reference
        // frame by Seiza's score.
        let shown = |group: &ChoiceGroup| !group.needs_grades && group.applies(&current);
        let mut headed: Vec<String> = Vec::new();
        for group in &list.groups {
            if let Some(section) = group.section.as_deref().and_then(|key| list.section(key)) {
                if !list.groups_in(&section.key).any(shown) {
                    continue;
                }
                let open = self.stack_sections.is_open(&list, section, &current);
                if !headed.contains(&section.key) {
                    headed.push(section.key.clone());
                    rows.push(Self::section_row(&list, section, open, &current, place, cx));
                }
                if !open {
                    continue;
                }
            }
            if shown(group) {
                rows.push(Self::group_row(group, choices, &current, place, cx));
            }
        }
        rows
    }

    /// A section's line, which opens or closes it, and while it is closed
    /// a summary of its choices.
    fn section_row(
        list: &ChoiceList,
        section: &ChoiceSection,
        open: bool,
        current: &serde_json::Value,
        place: ChoicesFor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = section.key.clone();
        let id = SharedString::from(format!("stack-{}-section-{key}", place.id()));
        let summary = (!open)
            .then(|| list.summary(&section.key, current, false))
            .filter(|summary| !summary.is_empty());
        column()
            .pt_1()
            .child(Self::fold(
                id,
                section.legend.clone(),
                open,
                cx,
                move |this| this.stack_sections.set(&key, !open),
            ))
            .children(summary.map(Self::note))
            .into_any_element()
    }

    /// One group's row of buttons, and a note with the chosen option's
    /// help. The group's help shows when the pointer rests on its label.
    fn group_row(
        group: &ChoiceGroup,
        choices: StackingChoices,
        current: &serde_json::Value,
        place: ChoicesFor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
                (items, chosen)
            }
            Control::Number {
                path, unit, steps, ..
            } => {
                let value = choices::get(current, path).and_then(serde_json::Value::as_f64);
                let items = steps
                    .iter()
                    .filter_map(|&step| {
                        Some((
                            choices::number_label(step, unit),
                            value == Some(step),
                            with_settings(choices, &[Setting::new(path.clone(), step)])?,
                        ))
                    })
                    .collect();
                (items, None)
            }
        };
        let label_id = SharedString::from(format!("stack-{}-{}-label", place.id(), group.key));
        SettingRow::new(
            group.legend.clone(),
            Self::choice_buttons(&group.key, place, items, cx),
        )
        .help(label_id, group.help.clone())
        .note(note.unwrap_or_default())
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_stacking::stacking::{StackDrizzle, StackFinalPass, StackMethod, METHOD_DETAILS};
    use psf_stacking::workspace::{FrameSelection, SELECTION_LIMITS};

    fn drizzled() -> StackingChoices {
        StackingChoices {
            method: StackMethod {
                drizzle: Some(StackDrizzle {
                    scale: 3,
                    drop_shrink: Some(0.5),
                }),
                ..StackMethod::default()
            },
            selection: Some(FrameSelection::default()),
            ..StackingChoices::default()
        }
    }

    #[test]
    fn every_choice_studio_offers_is_usable() {
        let list = StackingChoices::choice_list();
        let start = drizzled();
        for preset in &list.presets {
            assert!(
                with_preset(&list, start, preset).is_some(),
                "{}",
                preset.label
            );
        }
        for group in list.groups.iter().filter(|group| !group.needs_grades) {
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
        let list = StackingChoices::choice_list();
        let draft = list
            .presets
            .iter()
            .find(|preset| preset.label == "Draft")
            .unwrap();
        let start = drizzled();
        let next = with_preset(&list, start, draft).unwrap();
        assert_eq!(next.method.final_pass, StackFinalPass::Draft);
        assert_eq!(next.method.drizzle, None);
        assert_eq!(next.selection, start.selection);
    }

    /// Method details is closed under a summary while a preset holds, and
    /// open for a custom method, until a person opens or closes it. What a
    /// person chose is kept in the settings file and read back.
    #[test]
    fn sections_open_for_custom_choices_until_a_person_chooses() {
        let list = StackingChoices::choice_list();
        let details = list.section(METHOD_DETAILS).unwrap();
        let limits = list.section(SELECTION_LIMITS).unwrap();
        let recommended = choices::json(&StackingChoices {
            selection: Some(FrameSelection::default()),
            ..StackingChoices::default()
        });
        let custom = choices::json(
            &choices::apply(
                &StackingChoices {
                    selection: Some(FrameSelection::default()),
                    ..StackingChoices::default()
                },
                &[
                    Setting::new("method.registration", "similarity"),
                    Setting::new("selection.elongation_sigma", 2.0),
                ],
            )
            .unwrap(),
        );
        let sections = OpenSections::default();
        assert!(!sections.is_open(&list, details, &recommended));
        assert!(!sections.is_open(&list, limits, &recommended));
        assert!(sections.is_open(&list, details, &custom));
        assert!(sections.is_open(&list, limits, &custom));
        // Studio leaves out what needs quality grades.
        let summary = list.summary(METHOD_DETAILS, &recommended, false);
        assert!(
            summary.starts_with("Final pass: Reintegrate · "),
            "{summary}"
        );
        assert!(!summary.contains("Reference frame"), "{summary}");

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings").join("stack-sections.json");
        let mut kept = OpenSections::default();
        kept.open.insert(METHOD_DETAILS.into(), false);
        kept.write_to(&path).unwrap();
        let read = OpenSections::read_from(&path);
        assert!(!read.is_open(&list, details, &custom));
        assert!(read.is_open(&list, limits, &custom));
    }
}
