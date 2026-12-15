//! A step's settings as a video of the processing shows them.
//!
//! [`Document::step_settings`] lists a step's settings, each with its
//! label and its value as the inspector shows them, and whether the value
//! differs from the one a new step of the kind starts with.
//! [`Document::setting_changes`] lists the changed settings a picture can
//! be drawn without, and [`Document::with_setting_changes`] gives the
//! document with only the first of those changes made. A steps video shows
//! one key frame for each such change.
//!
//! The settings, their labels and their ranges come from
//! [`super::controls`], so a video shows a setting as the inspector does.

use super::controls::{at_path, control_value, set_control, shown_controls, step_controls};
use super::flow::is_tool_step;
use super::step_defaults::starting_settings;
use super::{Control, ControlContext, ControlKind, Document, StageKind, StepKind};
use serde_json::Value;
use uuid::Uuid;

/// The value of one setting.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    /// A slider's number, with the slider's range and how its number is
    /// written.
    Number {
        value: f64,
        min: f64,
        max: f64,
        decimals: u8,
        /// What follows the number, such as `px`. Empty for none.
        unit: String,
        /// Whether a value above 0 is written with a plus sign.
        signed: bool,
        /// Whether the value is written as a percentage: 0.4 as 40%.
        percent: bool,
    },
    /// A choice's label, a switch's On or Off, or a tool's setting as
    /// text.
    Word(String),
}

impl SettingValue {
    /// The value as the video writes it.
    pub fn text(&self) -> String {
        match self {
            Self::Word(word) => word.clone(),
            Self::Number {
                value,
                decimals,
                unit,
                signed,
                percent,
                ..
            } => {
                let (shown, decimals) = match percent {
                    true => (value * 100.0, 0),
                    false => (*value, usize::from(*decimals)),
                };
                let mut text = format!("{shown:.decimals$}");
                // Minus zero is written as zero.
                if text
                    .trim_start_matches('-')
                    .chars()
                    .all(|c| c == '0' || c == '.')
                {
                    text = text.trim_start_matches('-').to_string();
                } else if *signed && shown > 0.0 {
                    text.insert(0, '+');
                }
                match (percent, unit.is_empty()) {
                    (true, _) => format!("{text}%"),
                    (false, true) => text,
                    (false, false) => format!("{text} {unit}"),
                }
            }
        }
    }

    /// The value a `share` of the way from this one to `to`, from 0 to 1.
    /// A number moves evenly. A word changes halfway.
    pub fn toward(&self, to: &Self, share: f32) -> Self {
        let share = f64::from(share.clamp(0.0, 1.0));
        match (self, to) {
            (Self::Number { value: from, .. }, Self::Number { value: end, .. }) => {
                let mut now = to.clone();
                if let Self::Number { value, .. } = &mut now {
                    *value = from + (end - from) * share;
                }
                now
            }
            _ if share < 0.5 => self.clone(),
            _ => to.clone(),
        }
    }

    /// Where a number lies in its slider's range, from 0 to 1. `None` for
    /// a word, and for a number with no range.
    pub fn place(&self) -> Option<f32> {
        match self {
            Self::Number {
                value, min, max, ..
            } if max > min => Some(((value - min) / (max - min)).clamp(0.0, 1.0) as f32),
            _ => None,
        }
    }
}

/// One setting of a step.
#[derive(Clone, Debug, PartialEq)]
pub struct StepSetting {
    /// The step the setting is of.
    pub step: Uuid,
    /// The step's operation.
    pub operation: String,
    /// The keys down to the setting in the step's settings, joined by
    /// `/`, as its control has them.
    pub path: String,
    /// The setting's label, with its heading in front when it has one.
    pub label: String,
    pub value: SettingValue,
    /// The value a new step of the kind starts with, when the step's
    /// differs. A new step is taken with the step's own choices, such as
    /// a stretch of the step's kind.
    pub started: Option<SettingValue>,
    /// Whether the setting is one a person set: its value differs from a
    /// new step's, or it is a setting a tool was given.
    pub changed: bool,
    /// The setting's starting value as the settings hold it, for a slider
    /// or a switch whose value differs.
    started_as: Option<Value>,
}

/// One change to the settings of a picture's steps, as a video shows it:
/// a setting moved from the value a new step starts with to the value the
/// steps have.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingChange {
    /// The steps the change is made on: one, or several steps of one
    /// point that have the same change, such as the linked stretches of
    /// three inputs.
    pub steps: Vec<Uuid>,
    pub operation: String,
    pub path: String,
    pub label: String,
    pub from: SettingValue,
    pub to: SettingValue,
    from_as: Value,
}

/// A key of a tool's settings as words: `sharpen_stars` reads
/// "Sharpen stars".
fn words_of(key: &str) -> String {
    let words = key.replace(['_', '-'], " ");
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => words,
    }
}

/// A control's label, after its heading when the label does not say it.
fn label_of(control: &Control) -> String {
    match &control.heading {
        Some(heading)
            if !control
                .label
                .to_lowercase()
                .contains(&heading.to_lowercase()) =>
        {
            format!("{heading} · {}", control.label)
        }
        _ => control.label.clone(),
    }
}

/// The value `control` shows, as a video writes it.
fn value_of(control: &Control, shown: &Value) -> SettingValue {
    match &control.kind {
        ControlKind::Slider {
            min,
            max,
            decimals,
            unit,
            signed,
            percent,
            ..
        } => SettingValue::Number {
            value: shown.as_f64().unwrap_or(*min),
            min: *min,
            max: *max,
            decimals: *decimals,
            unit: unit.to_string(),
            signed: *signed,
            percent: *percent,
        },
        ControlKind::Choice { choices } => {
            let word = shown.as_str().unwrap_or_default();
            SettingValue::Word(
                choices
                    .iter()
                    .find(|choice| choice.value == word)
                    .map_or_else(|| words_of(word), |choice| choice.label.clone()),
            )
        }
        ControlKind::Switch => SettingValue::Word(
            match shown.as_bool() {
                Some(true) => "On",
                _ => "Off",
            }
            .to_string(),
        ),
        ControlKind::Expression => {
            SettingValue::Word(shown.as_str().unwrap_or_default().to_string())
        }
    }
}

/// The settings a new step of `operation` starts with. An operation whose
/// new step has none written starts with each control's own value.
fn new_step_settings(operation: &str) -> Value {
    match starting_settings(operation) {
        Value::Null => Value::Object(Default::default()),
        started => started,
    }
}

/// The settings a new step of `operation` starts with, with the choices
/// of `settings` made on them: a stretch of the kind `settings` has, with
/// that kind's starting values.
fn started_with_choices(operation: &str, settings: &Value, context: &ControlContext) -> Value {
    let mut started = new_step_settings(operation);
    for control in step_controls(operation).list() {
        if !matches!(control.kind, ControlKind::Choice { .. }) {
            continue;
        }
        let chosen = control_value(operation, settings, &control, context);
        if chosen != control_value(operation, &started, &control, context)
            && let Ok(next) = set_control(operation, &started, &control.path, &chosen, context)
        {
            started = next;
        }
    }
    started
}

impl Document {
    /// The settings of the step `id`, in the order the inspector lists
    /// them. A tool's step gives the settings the tool was given, which
    /// are those a person changed. A step that is not an operation, or
    /// has no settings, gives none.
    pub fn step_settings(&self, id: Uuid) -> Vec<StepSetting> {
        let Some((_, step)) = self.step(id) else {
            return Vec::new();
        };
        let StepKind::Operation {
            operation,
            settings,
            ..
        } = &step.kind
        else {
            return Vec::new();
        };
        if is_tool_step(step) {
            let given = settings["parameters"].as_object();
            return given
                .into_iter()
                .flatten()
                .filter_map(|(key, value)| {
                    let word = match value {
                        Value::Bool(on) => if *on { "On" } else { "Off" }.to_string(),
                        Value::Number(number) => number.to_string(),
                        Value::String(word) => words_of(word),
                        _ => return None,
                    };
                    Some(StepSetting {
                        step: id,
                        operation: operation.clone(),
                        path: format!("parameters/{key}"),
                        label: words_of(key),
                        value: SettingValue::Word(word),
                        started: None,
                        changed: true,
                        started_as: None,
                    })
                })
                .collect();
        }
        // A video shows a Pixel math step as one change: its expressions
        // are text a video does not write.
        if operation == super::step_operations::PIXEL_MATH {
            return Vec::new();
        }
        let context = self.control_context(id);
        let new = new_step_settings(operation);
        let started = started_with_choices(operation, settings, &context);
        shown_controls(operation, settings, &context)
            .iter()
            .map(|control| {
                let shown = control_value(operation, settings, control, &context);
                let value = value_of(control, &shown);
                let choice = matches!(control.kind, ControlKind::Choice { .. });
                // A choice is compared with a new step's own. Any other
                // setting is compared with a new step of the same
                // choices, and only when the step holds the setting: a
                // step saved before a setting existed runs without it,
                // which no person chose.
                let against = if choice { &new } else { &started };
                let before = (choice || at_path(settings, &control.path).is_some())
                    .then(|| control_value(operation, against, control, &context))
                    .filter(|before| *before != shown && value_of(control, before) != value);
                StepSetting {
                    step: id,
                    operation: operation.clone(),
                    path: control.path.clone(),
                    label: label_of(control),
                    started: before.as_ref().map(|before| value_of(control, before)),
                    changed: before.is_some(),
                    started_as: before.filter(|_| !choice),
                    value,
                }
            })
            .collect()
    }

    /// Whether the picture can be drawn with other settings of the step
    /// `id` without a run: the step is on, is no tool's, and comes after
    /// the inputs' steps before the stretch, whose results the prepared
    /// picture holds.
    fn drawn_from_its_settings(&self, id: Uuid) -> bool {
        self.step_as_applied(id).is_some_and(|(stage, step)| {
            step.enabled
                && !is_tool_step(&step)
                && !matches!(stage, StageKind::Sources | StageKind::Linear)
        })
    }

    /// The changes to the settings of `steps`, in the order a video shows
    /// them: the steps in the order given, and each step's sliders and
    /// switches in the inspector's order. Only settings that differ from a
    /// new step's are listed, and only for steps the picture can be drawn
    /// with other settings of. Steps of `steps` with the same change share
    /// one.
    ///
    /// A choice, such as a stretch's kind, is not a change of its own: a
    /// new step is taken with the step's choices.
    pub fn setting_changes(&self, steps: &[Uuid]) -> Vec<SettingChange> {
        let mut changes: Vec<SettingChange> = Vec::new();
        for id in steps {
            if !self.drawn_from_its_settings(*id) {
                continue;
            }
            for setting in self.step_settings(*id) {
                let (Some(from), Some(from_as)) = (setting.started, setting.started_as) else {
                    continue;
                };
                let same = changes.iter_mut().find(|change| {
                    change.operation == setting.operation
                        && change.path == setting.path
                        && change.from == from
                        && change.to == setting.value
                });
                match same {
                    Some(change) => change.steps.push(*id),
                    None => changes.push(SettingChange {
                        steps: vec![*id],
                        operation: setting.operation,
                        path: setting.path,
                        label: setting.label,
                        from,
                        to: setting.value,
                        from_as,
                    }),
                }
            }
        }
        changes
    }

    /// The document with only the first `made` of
    /// [`Self::setting_changes`] of `steps` made: each later change's
    /// setting has the value a new step starts with. With `made` at the
    /// number of changes or above, the document as it is.
    ///
    /// A setting is put back as its control sets it. Stretches that are
    /// linked are not kept equal here: each step is changed alone, so a
    /// picture of one input's step leaves the other inputs as they are.
    pub fn with_setting_changes(&self, steps: &[Uuid], made: usize) -> Document {
        let changes = self.setting_changes(steps);
        let mut earlier = self.clone();
        // The last change first, so a setting shown only while another
        // has its value is put back before that one.
        for change in changes.iter().skip(made).rev() {
            for id in &change.steps {
                let context = earlier.control_context(*id);
                let Some((
                    _,
                    super::StepRecord {
                        kind: StepKind::Operation { settings, .. },
                        ..
                    },
                )) = earlier.step_mut(*id)
                else {
                    continue;
                };
                if let Ok(back) = set_control(
                    &change.operation,
                    settings,
                    &change.path,
                    &change.from_as,
                    &context,
                ) {
                    *settings = back;
                }
            }
        }
        earlier
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_steps::Accepts;
    use crate::studio::flow::flow_operations as op;
    use crate::studio::{new_stretch, StepRecord};
    use serde_json::json;

    fn step(operation: &str, settings: Value) -> StepRecord {
        StepRecord::new(StepKind::Operation {
            operation: operation.to_string(),
            accepts: Accepts::Either,
            settings,
        })
    }

    /// A picture of one stretch, as a new step has it.
    fn stretched() -> (Document, Uuid) {
        let mut document = Document::new("Stretched");
        let stretch = step(op::STRETCH, json!({ "model": new_stretch("layered-hdr") }));
        let id = stretch.id;
        document
            .insert_step(StageKind::Stretch, 0, stretch)
            .unwrap();
        (document, id)
    }

    /// Sets the setting labeled `label` of the step `id`, as its control
    /// does.
    fn set(document: &mut Document, id: Uuid, label: &str, value: Value) {
        let context = document.control_context(id);
        let (operation, settings) = match &document.step(id).unwrap().1.kind {
            StepKind::Operation {
                operation,
                settings,
                ..
            } => (operation.clone(), settings.clone()),
            _ => unreachable!("the step is an operation"),
        };
        let control = shown_controls(&operation, &settings, &context)
            .into_iter()
            .find(|control| control.label == label)
            .unwrap_or_else(|| panic!("no setting is labeled {label}"));
        let next = set_control(&operation, &settings, &control.path, &value, &context).unwrap();
        assert!(document.set_step_settings(id, next));
    }

    fn setting(document: &Document, id: Uuid, label: &str) -> StepSetting {
        document
            .step_settings(id)
            .into_iter()
            .find(|setting| setting.label == label)
            .unwrap_or_else(|| panic!("no setting is labeled {label}"))
    }

    #[test]
    fn a_value_is_written_as_its_slider_writes_it() {
        let number = |value: f64, decimals, unit: &str, signed, percent| SettingValue::Number {
            value,
            min: -1.0,
            max: 1.0,
            decimals,
            unit: unit.to_string(),
            signed,
            percent,
        };
        assert_eq!(number(0.06, 2, "", false, false).text(), "0.06");
        assert_eq!(number(0.5, 1, "px", false, false).text(), "0.5 px");
        assert_eq!(number(0.25, 2, "", true, false).text(), "+0.25");
        assert_eq!(number(-0.25, 2, "", true, false).text(), "-0.25");
        assert_eq!(number(-0.001, 2, "", true, false).text(), "0.00");
        assert_eq!(number(0.4, 2, "", false, true).text(), "40%");
        assert_eq!(SettingValue::Word("On".to_string()).text(), "On");

        // A number moves evenly to another, and a word changes halfway.
        let (from, to) = (
            number(0.0, 2, "", false, false),
            number(0.5, 2, "", false, false),
        );
        assert_eq!(from.toward(&to, 0.5).text(), "0.25");
        assert_eq!(from.toward(&to, 2.0), to);
        assert_eq!(to.place(), Some(0.75));
        let (off, on) = (
            SettingValue::Word("Off".to_string()),
            SettingValue::Word("On".to_string()),
        );
        assert_eq!(off.toward(&on, 0.4), off);
        assert_eq!(off.toward(&on, 0.6), on);
        assert_eq!(on.place(), None);
    }

    #[test]
    fn a_new_step_has_no_changed_setting() {
        let (document, id) = stretched();
        let settings = document.step_settings(id);
        assert!(settings.len() > 3, "{settings:?}");
        assert!(settings.iter().all(|setting| !setting.changed));
        assert!(settings.iter().all(|setting| setting.started.is_none()));
        assert!(document.setting_changes(&[id]).is_empty());
        assert_eq!(document.with_setting_changes(&[id], 0), document);
    }

    #[test]
    fn a_setting_that_differs_from_a_new_step_s_is_a_change() {
        let (mut document, id) = stretched();
        let new = document.clone();
        set(&mut document, id, "Sky floor", json!(0.06));
        let sky = setting(&document, id, "Sky floor");
        assert!(sky.changed);
        assert_eq!(sky.value.text(), "0.06");
        assert_eq!(
            sky.started.as_ref().map(SettingValue::text).as_deref(),
            Some("0.00")
        );
        assert!(!setting(&document, id, "Black point").changed);

        set(&mut document, id, "Black point", json!(0.8));
        let changes = document.setting_changes(&[id]);
        // In the inspector's order, whichever was set first.
        let labels: Vec<&str> = changes.iter().map(|change| change.label.as_str()).collect();
        assert_eq!(labels, ["Black point", "Sky floor"]);
        assert_eq!(changes[1].from.text(), "0.00");
        assert_eq!(changes[1].to.text(), "0.06");
        assert_eq!(changes[0].steps, [id]);

        // The document with none of the changes is the new step's, with
        // the first it has the black point alone, and with both it is as
        // it is.
        assert_eq!(document.with_setting_changes(&[id], 0), new);
        let first = document.with_setting_changes(&[id], 1);
        assert_eq!(setting(&first, id, "Black point").value.text(), "0.80");
        assert_eq!(setting(&first, id, "Sky floor").value.text(), "0.00");
        assert_eq!(document.with_setting_changes(&[id], 2), document);
        assert_eq!(document.with_setting_changes(&[id], 9), document);
    }

    #[test]
    fn a_stretch_of_another_kind_is_compared_with_a_new_one_of_that_kind() {
        let mut document = Document::new("Stretched");
        let stretch = step(op::STRETCH, json!({ "model": new_stretch("asinh") }));
        let id = stretch.id;
        document
            .insert_step(StageKind::Stretch, 0, stretch)
            .unwrap();
        let settings = document.step_settings(id);
        // The kind differs from a new step's, and nothing else does.
        let changed: Vec<&str> = settings
            .iter()
            .filter(|setting| setting.changed)
            .map(|setting| setting.label.as_str())
            .collect();
        assert_eq!(changed, ["Stretch"]);
        // A choice is no change a key frame makes.
        assert!(document.setting_changes(&[id]).is_empty());
    }

    #[test]
    fn a_setting_a_saved_step_lacks_is_no_change() {
        // A stretch saved before it had a faint light setting runs with
        // none, which differs from a new stretch's.
        let (mut document, id) = stretched();
        let mut model = new_stretch("layered-hdr");
        model
            .as_object_mut()
            .unwrap()
            .remove(crate::studio::FAINT_LIGHT);
        assert!(document.set_step_settings(id, json!({ "model": model })));
        let faint = setting(&document, id, "Faint light");
        assert_eq!(faint.value.text(), "0.00");
        assert!(!faint.changed);
        assert!(document.setting_changes(&[id]).is_empty());
    }

    #[test]
    fn steps_the_picture_is_not_redrawn_from_have_no_changes_to_show() {
        let mut document = Document::new("Processed");
        // A step before the stretch is prepared into the picture.
        let background = step(op::BACKGROUND, starting_settings(op::BACKGROUND));
        let background_id = background.id;
        document
            .insert_step(StageKind::Linear, 0, background)
            .unwrap();
        set(&mut document, background_id, "Amount", json!(0.5));
        assert!(setting(&document, background_id, "Amount").changed);
        assert!(document.setting_changes(&[background_id]).is_empty());

        // A tool's step lists what the tool was given.
        let tool = step(
            op::SHARPENING,
            json!({ "provider": "a-tool", "parameters": { "sharpen_stars": 0.4, "halo": true } }),
        );
        let tool_id = tool.id;
        document.insert_step(StageKind::Linear, 1, tool).unwrap();
        let given: Vec<(String, String)> = document
            .step_settings(tool_id)
            .into_iter()
            .map(|setting| (setting.label, setting.value.text()))
            .collect();
        assert!(given.contains(&("Sharpen stars".to_string(), "0.4".to_string())));
        assert!(given.contains(&("Halo".to_string(), "On".to_string())));
        assert!(document.setting_changes(&[tool_id]).is_empty());

        // A step that is off is not drawn at all.
        let (mut stretched, id) = stretched();
        set(&mut stretched, id, "Sky floor", json!(0.06));
        assert_eq!(stretched.setting_changes(&[id]).len(), 1);
        stretched.set_step_enabled(id, false);
        assert!(stretched.setting_changes(&[id]).is_empty());
    }

    #[test]
    fn steps_with_the_same_change_share_it() {
        let mut document = Document::new("Stretched");
        let mut ids = Vec::new();
        for band in ["r", "g", "b"] {
            let stretch =
                step(op::STRETCH, json!({ "model": new_stretch("layered-hdr") })).for_band(band);
            ids.push(stretch.id);
            document
                .insert_step(StageKind::Stretch, usize::MAX, stretch)
                .unwrap();
        }
        for id in &ids[..2] {
            set(&mut document, *id, "Sky floor", json!(0.06));
        }
        set(&mut document, ids[2], "Sky floor", json!(0.1));
        let changes = document.setting_changes(&ids);
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].steps, ids[..2]);
        assert_eq!(changes[1].steps, ids[2..]);
        // With the first change alone, the third step is as it started.
        let first = document.with_setting_changes(&ids, 1);
        assert_eq!(setting(&first, ids[0], "Sky floor").value.text(), "0.06");
        assert_eq!(setting(&first, ids[2], "Sky floor").value.text(), "0.00");
    }
}
