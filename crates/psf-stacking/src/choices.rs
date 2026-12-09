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

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One path set to one value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    /// A dotted path into the value's JSON, such as `drizzle.scale`.
    pub path: String,
    /// What the path takes. `null` clears an optional setting.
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
pub struct Condition {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<Value>,
}

/// One choice of a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
pub struct ChoiceGroup {
    /// A stable name for the group, for ids and tests.
    pub key: String,
    pub legend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// The group matters only while this holds. A page shows it disabled or
    /// hides it otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_when: Option<Condition>,
    /// The group needs PSF Guard's quality grades, which a program
    /// without a catalog, such as PSF Studio, does not have.
    #[serde(default)]
    pub needs_grades: bool,
    pub control: Control,
}

impl ChoiceGroup {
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
pub struct Preset {
    pub label: String,
    pub help: String,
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
}
