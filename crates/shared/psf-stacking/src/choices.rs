//! Settings described once, for every program that shows them.
//!
//! A setting's label, help, choices, default and limits are written here, in
//! Rust, and PSF Guard's settings page and PSF Studio both draw their
//! controls from the same list ([`ChoiceGroup`]), so the two apps label,
//! explain and apply each choice the same way. The server sends the list to
//! the page as JSON.
//!
//! A choice changes a settings value through [`Setting`]s: a dotted path
//! into the value's JSON, such as `drizzle.scale`, and the JSON the path
//! takes. A choice is current when every one of its settings holds. Paths
//! address the value's serde form, so a choice never needs code of its own
//! in either app.
//!
//! A [`ChoiceSection`] collapses groups that a preset or a level stands
//! for, so a long list fits a page. Both apps show a closed section's
//! [`ChoiceList::summary`] and open it by itself while its choices are
//! custom ([`ChoiceList::opens_by_itself`]).

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One path set to one value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "ChoiceSetting"))]
pub struct Setting {
    /// A dotted path into the value's JSON, such as `drizzle.scale`.
    pub path: String,
    /// What the path takes. `null` clears an optional setting.
    #[cfg_attr(feature = "ts", ts(type = "unknown"))]
    pub value: Value,
}

impl Setting {
    pub fn new(path: impl Into<String>, value: impl Serialize) -> Self {
        Self {
            path: path.into(),
            value: json(&value),
        }
    }

    /// This setting with `prefix.` before its path, for a value held inside
    /// a larger one.
    fn under(mut self, prefix: &str) -> Self {
        self.path = format!("{prefix}.{}", self.path);
        self
    }
}

/// When a group applies: while `path` holds `equals`, or, with `equals`
/// absent, while `path` is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "ChoiceCondition"))]
pub struct Condition {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "unknown"))]
    pub equals: Option<Value>,
}

/// One choice of a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChoiceOption {
    pub label: String,
    pub help: String,
    /// What choosing it sets, in order.
    pub sets: Vec<Setting>,
    /// Whether the default value has this choice.
    pub recommended: bool,
}

/// How a group is chosen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "ChoiceControl"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Control {
    /// One of a few choices.
    Options { options: Vec<ChoiceOption> },
    /// A number at `path`, from `minimum` to `maximum`. `steps` are values
    /// worth offering as buttons where there is no field to type in.
    Number {
        path: String,
        minimum: f64,
        maximum: f64,
        step: f64,
        default: f64,
        unit: String,
        steps: Vec<f64>,
    },
}

/// A setting as a person sees it: a legend, help, and its control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChoiceGroup {
    /// A stable name for the group, for ids and tests.
    pub key: String,
    pub legend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub help: Option<String>,
    /// The group matters only while this holds. A page shows it disabled or
    /// hides it otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub applies_when: Option<Condition>,
    /// The group needs PSF Guard's quality grades, which a program
    /// without a catalog, such as PSF Studio, does not have.
    #[serde(default)]
    pub needs_grades: bool,
    /// The key of the [`ChoiceSection`] the group is collapsed under, if
    /// any. Absent: the group always shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub section: Option<String>,
    /// The legend as a closed section's summary names the group, when
    /// shorter than `legend`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub short: Option<String>,
    pub control: Control,
}

/// Groups shown together and collapsed until opened. A closed section shows
/// a one-line summary of its groups' current choices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChoiceSection {
    pub key: String,
    pub legend: String,
    /// The group whose options stand for the section's choices, such as
    /// frame selection's levels for its limits. Absent: the presets. While
    /// none of them holds, the section opens by itself, so a custom choice
    /// is never out of sight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub follows: Option<String>,
}

/// Every choice of a settings value: its presets, sections and groups.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChoiceList {
    pub presets: Vec<Preset>,
    /// The path of the value the presets set, when they set part of a
    /// larger one. Absent: the whole value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub presets_at: Option<String>,
    pub sections: Vec<ChoiceSection>,
    pub groups: Vec<ChoiceGroup>,
}

impl ChoiceList {
    /// The part of `value` the presets set.
    fn preset_part<'a>(&self, value: &'a Value) -> Option<&'a Value> {
        match &self.presets_at {
            Some(path) => get(value, path),
            None => Some(value),
        }
    }

    /// The preset `value` follows, if any.
    pub fn preset_of(&self, value: &Value) -> Option<&Preset> {
        let part = self.preset_part(value)?;
        self.presets.iter().find(|preset| preset.is(part))
    }

    /// `value` with `preset` chosen.
    pub fn apply_preset(&self, preset: &Preset, value: &Value) -> Value {
        match &self.presets_at {
            Some(path) => {
                let mut next = value.clone();
                let part = get(value, path).cloned().unwrap_or(Value::Null);
                set(&mut next, path, preset.apply(&part));
                next
            }
            None => preset.apply(value),
        }
    }

    pub fn section(&self, key: &str) -> Option<&ChoiceSection> {
        self.sections.iter().find(|section| section.key == key)
    }

    /// The groups collapsed under `section`, in order.
    pub fn groups_in<'a>(&'a self, section: &'a str) -> impl Iterator<Item = &'a ChoiceGroup> {
        self.groups
            .iter()
            .filter(move |group| group.section.as_deref() == Some(section))
    }

    /// Whether `section` opens by itself for `value`: while none of the
    /// choices it follows holds.
    pub fn opens_by_itself(&self, section: &ChoiceSection, value: &Value) -> bool {
        match &section.follows {
            None => !self.presets.is_empty() && self.preset_of(value).is_none(),
            Some(key) => self
                .groups
                .iter()
                .find(|group| &group.key == key)
                .is_some_and(|group| match &group.control {
                    Control::Options { options } => {
                        !options.iter().any(|option| holds(value, &option.sets))
                    }
                    Control::Number { .. } => false,
                }),
        }
    }

    /// A closed section's summary: each group that applies, by its short
    /// legend, with its current choice. Groups that need quality grades are
    /// left out unless `with_grades`.
    pub fn summary(&self, section: &str, value: &Value, with_grades: bool) -> String {
        self.groups_in(section)
            .filter(|group| (with_grades || !group.needs_grades) && group.applies(value))
            .filter_map(|group| {
                let chosen = group.chosen_label(value)?;
                Some(format!(
                    "{}: {chosen}",
                    group.short.as_deref().unwrap_or(&group.legend)
                ))
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// A number as a button or a summary shows it: no decimals for a whole one.
pub fn number_label(value: f64, unit: &str) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}{unit}")
    } else {
        format!("{value}{unit}")
    }
}

impl ChoiceGroup {
    /// The label of the group's current choice in `value`.
    pub fn chosen_label(&self, value: &Value) -> Option<String> {
        match &self.control {
            Control::Options { options } => options
                .iter()
                .find(|option| holds(value, &option.sets))
                .map(|option| option.label.clone()),
            Control::Number {
                path,
                unit,
                default,
                ..
            } => Some(number_label(
                get(value, path).and_then(Value::as_f64).unwrap_or(*default),
                unit,
            )),
        }
    }

    /// This group for a value held at `prefix` inside a larger one.
    pub fn under(mut self, prefix: &str) -> Self {
        self.applies_when = self.applies_when.map(|mut condition| {
            condition.path = format!("{prefix}.{}", condition.path);
            condition
        });
        self.control = match self.control {
            Control::Options { options } => Control::Options {
                options: options
                    .into_iter()
                    .map(|option| ChoiceOption {
                        sets: option
                            .sets
                            .into_iter()
                            .map(|setting| setting.under(prefix))
                            .collect(),
                        ..option
                    })
                    .collect(),
            },
            Control::Number {
                path,
                minimum,
                maximum,
                step,
                default,
                unit,
                steps,
            } => Control::Number {
                path: format!("{prefix}.{path}"),
                minimum,
                maximum,
                step,
                default,
                unit,
                steps,
            },
        };
        self
    }

    /// Whether the group matters for `value`.
    pub fn applies(&self, value: &Value) -> bool {
        self.applies_when
            .as_ref()
            .is_none_or(|condition| match &condition.equals {
                Some(equals) => get(value, &condition.path) == Some(equals),
                None => get(value, &condition.path).is_some(),
            })
    }
}

/// A preset: a whole value, apart from the paths it keeps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "ChoicePreset"))]
pub struct Preset {
    pub label: String,
    pub help: String,
    #[cfg_attr(feature = "ts", ts(type = "unknown"))]
    pub value: Value,
    /// Paths whose current value the preset keeps.
    pub keeps: Vec<String>,
}

impl Preset {
    /// `current` with this preset chosen.
    pub fn apply(&self, current: &Value) -> Value {
        let mut next = self.value.clone();
        for path in &self.keeps {
            set(
                &mut next,
                path,
                get(current, path).cloned().unwrap_or(Value::Null),
            );
        }
        next
    }

    /// Whether `current` is this preset.
    pub fn is(&self, current: &Value) -> bool {
        &self.apply(current) == current
    }
}

/// `value` as JSON, its floats written as their shortest form, the way a
/// page receives them, so a choice compares equal on both sides.
pub fn json(value: &impl Serialize) -> Value {
    let text = serde_json::to_string(value).expect("a setting serializes");
    serde_json::from_str(&text).expect("serialized JSON reads back")
}

/// What `path` holds in `value`; `None` when it is absent or null.
pub fn get<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(value, |value, key| value.get(key))
        .filter(|value| !value.is_null())
}

/// Set `path` in `value`, making the objects on the way.
pub fn set(value: &mut Value, path: &str, new: Value) {
    let mut keys = path.split('.').peekable();
    let mut at = value;
    while let Some(key) = keys.next() {
        if !at.is_object() {
            *at = Value::Object(Default::default());
        }
        let object = at.as_object_mut().expect("an object");
        if keys.peek().is_none() {
            if new.is_null() {
                object.remove(key);
            } else {
                object.insert(key.to_string(), new);
            }
            return;
        }
        at = object.entry(key).or_insert(Value::Null);
    }
}

/// Whether every one of `sets` holds in `value`.
pub fn holds(value: &Value, sets: &[Setting]) -> bool {
    sets.iter().all(|setting| {
        get(value, &setting.path) == Some(&setting.value).filter(|value| !value.is_null())
    })
}

/// `value` with `sets` applied, read back as a `T`.
pub fn apply<T: Serialize + DeserializeOwned>(value: &T, sets: &[Setting]) -> Result<T, String> {
    let mut next = json(value);
    for setting in sets {
        set(&mut next, &setting.path, setting.value.clone());
    }
    serde_json::from_value(next).map_err(|error| error.to_string())
}

/// The options of `options` with `recommended` marked against `default`.
pub fn with_recommended(default: &Value, options: Vec<ChoiceOption>) -> Vec<ChoiceOption> {
    options
        .into_iter()
        .map(|option| ChoiceOption {
            recommended: holds(default, &option.sets),
            ..option
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json as literal;

    #[test]
    fn a_path_is_set_and_read_through_the_objects_on_its_way() {
        let mut value = literal!({ "a": 1 });
        set(&mut value, "b.c", literal!(2));
        assert_eq!(value, literal!({ "a": 1, "b": { "c": 2 } }));
        assert_eq!(get(&value, "b.c"), Some(&literal!(2)));
        assert_eq!(get(&value, "b.d"), None);
        set(&mut value, "b", Value::Null);
        assert_eq!(value, literal!({ "a": 1 }));
        assert!(holds(&value, &[Setting::new("b", Value::Null)]));
        assert!(!holds(&value, &[Setting::new("b.c", 2)]));
    }

    #[test]
    fn a_float_compares_as_the_page_reads_it() {
        #[derive(Serialize)]
        struct Holder {
            x: f32,
        }
        assert_eq!(json(&0.7_f32), literal!(0.7));
        assert!(holds(
            &json(&Holder { x: 0.7 }),
            &[Setting::new("x", 0.7_f32)]
        ));
    }

    #[test]
    fn a_preset_keeps_the_paths_it_names() {
        let preset = Preset {
            label: "P".into(),
            help: String::new(),
            value: literal!({ "a": 1, "b": 2 }),
            keeps: vec!["b".into(), "c".into()],
        };
        assert_eq!(
            preset.apply(&literal!({ "a": 5, "b": 3, "c": 4 })),
            literal!({ "a": 1, "b": 3, "c": 4 })
        );
        assert!(preset.is(&literal!({ "a": 1, "b": 9 })));
        assert!(!preset.is(&literal!({ "a": 2, "b": 9 })));
    }

    #[test]
    fn a_section_sums_up_its_groups_and_opens_for_a_custom_choice() {
        let option = |label: &str, path: &str, value: i64| ChoiceOption {
            label: label.into(),
            help: String::new(),
            sets: vec![Setting::new(path, value)],
            recommended: false,
        };
        let group = |key: &str, legend: &str, short: Option<&str>, options| ChoiceGroup {
            key: key.into(),
            legend: legend.into(),
            help: None,
            applies_when: None,
            needs_grades: false,
            section: Some("details".into()),
            short: short.map(String::from),
            control: Control::Options { options },
        };
        let list = ChoiceList {
            presets: vec![Preset {
                label: "Usual".into(),
                help: String::new(),
                value: literal!({ "a": 1, "b": 1 }),
                keeps: Vec::new(),
            }],
            presets_at: Some("inner".into()),
            sections: vec![ChoiceSection {
                key: "details".into(),
                legend: "Details".into(),
                follows: None,
            }],
            groups: vec![
                group(
                    "a",
                    "First setting",
                    Some("First"),
                    vec![option("One", "inner.a", 1), option("Two", "inner.a", 2)],
                ),
                group("b", "Second", None, vec![option("One", "inner.b", 1)]),
            ],
        };
        let section = &list.sections[0];
        let usual = literal!({ "inner": { "a": 1, "b": 1 }, "other": 3 });
        assert_eq!(
            list.summary("details", &usual, false),
            "First: One · Second: One"
        );
        assert!(!list.opens_by_itself(section, &usual));

        let custom = literal!({ "inner": { "a": 2, "b": 1 } });
        assert_eq!(list.preset_of(&custom), None);
        assert!(list.opens_by_itself(section, &custom));
        assert_eq!(
            list.apply_preset(&list.presets[0], &custom),
            literal!({ "inner": { "a": 1, "b": 1 } })
        );
        assert_eq!(number_label(1.0, "°"), "1°");
        assert_eq!(number_label(2.5, "°"), "2.5°");
    }
}
